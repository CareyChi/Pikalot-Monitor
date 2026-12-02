use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    extensions,
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    snapshot::SnapshotStore,
};
use axum::{
    extract::Path as RoutePath,
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Extension, Router,
};
use pikalot_core::{
    storage::{Database, Result as StorageResult},
    theme::{self, ThemeManifest, ThemeRecord},
};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::{json, Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

mod archive;
mod package;
mod settings;

pub(super) const PACKAGE_SIZE_LIMIT: usize = 20_000_000;

pub(super) async fn cleanup_imports(data_dir: &Path) -> StorageResult<()> {
    let data_dir = data_dir.to_owned();
    tokio::task::spawn_blocking(move || package::cleanup_imports(&data_dir)).await?
}

#[cfg(test)]
mod tests;

pub(super) fn mount(router: Router) -> Router {
    let router = router
        .route(
            "/api/v1/themes",
            get(list).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/themes/fallback",
            put(set_fallback).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/themes/{id}/activate",
            post(activate).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/themes/{id}/settings",
            get(settings::get_values)
                .put(settings::put_values)
                .layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/themes/{id}/settings/reset",
            post(settings::reset_values).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        );
    package::mount(router)
}

fn internal<T>(result: StorageResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        tracing::error!(%error, "主题操作失败");
        ApiError::new(ErrorCode::Internal, "主题操作失败")
    })
}

pub(super) struct LoadedTheme {
    pub(super) record: ThemeRecord,
    pub(super) manifest: Option<ThemeManifest>,
    pub(super) load_error: Option<String>,
}

impl LoadedTheme {
    pub(super) fn new(record: ThemeRecord, diagnostics_dir: Option<&Path>) -> Self {
        let manifest = parse_manifest(&record, &record.manifest);
        let load_error = diagnostics_dir.and_then(|data_dir| {
            if manifest.is_none() {
                Some("主题清单损坏".into())
            } else if record.builtin {
                None
            } else {
                package_error(data_dir, &record)
            }
        });
        Self {
            record,
            manifest,
            load_error,
        }
    }

    pub(super) fn assets_base(&self) -> Option<String> {
        (!self.record.builtin).then(|| {
            format!(
                "/themes/{}/{}",
                encode_segment(&self.record.id),
                encode_segment(&self.record.revision)
            )
        })
    }

    pub(super) fn settings(&self) -> Map<String, Value> {
        self.manifest.as_ref().map_or_else(Map::new, |manifest| {
            theme::settings_with_defaults(&manifest.settings_schema, self.record.settings.as_ref())
        })
    }
}

fn parse_manifest(record: &ThemeRecord, value: &str) -> Option<ThemeManifest> {
    let manifest: ThemeManifest = serde_json::from_str(value).ok()?;
    (manifest.id == record.id && manifest.version == record.version).then_some(manifest)
}

fn package_error(data_dir: &Path, record: &ThemeRecord) -> Option<String> {
    let Some(manifest) = package_file(data_dir, record, "theme.json") else {
        return Some("主题文件缺失：theme.json".into());
    };
    match fs::read_to_string(manifest) {
        Ok(value) if parse_manifest(record, &value).is_some() => (),
        _ => return Some("主题清单损坏".into()),
    }
    ["index.js", "style.css"]
        .into_iter()
        .find(|path| package_file(data_dir, record, path).is_none())
        .map(|path| format!("主题文件缺失：{path}"))
}

pub(super) fn active_record(conn: &Connection) -> StorageResult<ThemeRecord> {
    let id = theme::active_theme_id(conn)?;
    theme::read_theme(conn, &id)?.ok_or_else(|| "启用主题记录不存在".into())
}

pub(super) fn active_manifest(conn: &Connection) -> StorageResult<Option<ThemeManifest>> {
    let theme = active_record(conn)?;
    Ok(parse_manifest(&theme, &theme.manifest))
}

pub(super) async fn current(
    database: &Database,
    include_error: bool,
) -> StorageResult<(LoadedTheme, Vec<String>)> {
    let data_dir = database.data_dir().to_owned();
    database
        .read(move |conn| {
            let tx = conn.unchecked_transaction()?;
            let record = active_record(&tx)?;
            let theme = LoadedTheme::new(record, include_error.then_some(data_dir.as_path()));
            let modules = extensions::open_modules(&tx, theme.manifest.as_ref())?;
            Ok((theme, modules))
        })
        .await
}

#[derive(Serialize)]
struct ThemeEntry {
    id: String,
    name: String,
    version: String,
    author: String,
    sdk_version: String,
    requires: Vec<String>,
    optional: Vec<String>,
    settings_schema: Vec<theme::SettingField>,
    assets_base: Option<String>,
    official: bool,
    builtin: bool,
    active: bool,
    missing_extensions: Vec<String>,
    load_error: Option<String>,
}

async fn list(
    _auth: ApiAuth,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    let database = context.database();
    let data_dir = database.data_dir().to_owned();
    let entries = internal(
        database
            .read(move |conn| {
                let tx = conn.unchecked_transaction()?;
                let active = theme::active_theme_id(&tx)?;
                theme::list_themes(&tx)?
                    .into_iter()
                    .map(|record| {
                        let theme = LoadedTheme::new(record, Some(&data_dir));
                        let assets_base = theme.assets_base();
                        let manifest = theme.manifest;
                        let missing_extensions = match &manifest {
                            Some(manifest) => {
                                extensions::missing_required(&tx, &manifest.requires)?
                            }
                            None => Vec::new(),
                        };
                        let (name, author, sdk_version, requires, optional, settings_schema) =
                            manifest
                                .map(|m| {
                                    (
                                        m.name,
                                        m.author,
                                        m.sdk_version,
                                        m.requires,
                                        m.optional,
                                        m.settings_schema,
                                    )
                                })
                                .unwrap_or_default();
                        Ok(ThemeEntry {
                            active: theme.record.id == active,
                            id: theme.record.id,
                            version: theme.record.version,
                            name,
                            author,
                            sdk_version,
                            requires,
                            optional,
                            settings_schema,
                            assets_base,
                            official: theme.record.builtin,
                            builtin: theme.record.builtin,
                            missing_extensions,
                            load_error: theme.load_error,
                        })
                    })
                    .collect::<StorageResult<Vec<_>>>()
            })
            .await,
    )?;
    Ok(ok_data(entries))
}

async fn set_fallback(
    _auth: ApiAuth,
    Extension(snapshot): Extension<SnapshotStore>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    let Value::Object(fields) = body else {
        return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象"));
    };
    let enabled = fields
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| {
            let reason = if fields.contains_key("enabled") {
                "invalid"
            } else {
                "required"
            };
            ApiError::validation("请检查请求字段", [("enabled".into(), reason.into())].into())
        })?;
    internal(
        snapshot
            .database()
            .write(move |tx| {
                tx.execute(
                    "UPDATE settings SET value = ?1 WHERE key = 'theme_fallback_enabled'",
                    [json!(enabled).to_string()],
                )?;
                Ok(())
            })
            .await,
    )?;
    internal(snapshot.refresh_once().await)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn activate(
    _auth: ApiAuth,
    RoutePath(id): RoutePath<String>,
    Extension(snapshot): Extension<SnapshotStore>,
) -> Result<StatusCode, ApiError> {
    internal(
        snapshot
            .database()
            .write(move |tx| {
                let Some(record) = theme::read_theme(tx, &id)? else {
                    return Ok(Err(ApiError::new(ErrorCode::NotFound, "主题不存在")));
                };
                let Some(manifest) = parse_manifest(&record, &record.manifest) else {
                    return Ok(Err(ApiError::new(ErrorCode::Conflict, "主题清单损坏")));
                };
                if manifest.sdk_version.split('.').next() != Some("1") {
                    return Ok(Err(ApiError::new(
                        ErrorCode::Conflict,
                        "主题 SDK 主版本不匹配",
                    )));
                }
                if !extensions::missing_required(tx, &manifest.requires)?.is_empty() {
                    return Ok(Err(ApiError::new(
                        ErrorCode::Conflict,
                        "主题所需扩展未启用",
                    )));
                }
                tx.execute(
                    "UPDATE settings SET value = ?1 WHERE key = 'active_theme_id'",
                    [json!(id).to_string()],
                )?;
                Ok(Ok(()))
            })
            .await,
    )??;
    internal(snapshot.refresh_once().await)?;
    Ok(StatusCode::NO_CONTENT)
}

fn encode_segment(segment: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(&mut encoded, "%{byte:02X}").unwrap();
        }
    }
    encoded
}

fn path_segment(segment: &str) -> bool {
    !segment.is_empty()
        && !segment.ends_with(['.', ' '])
        && !segment.contains(['/', '\\', ':', '\0'])
}

fn package_file(data_dir: &Path, record: &ThemeRecord, path: &str) -> Option<PathBuf> {
    if !path_segment(&record.id) || !path_segment(&record.revision) {
        return None;
    }
    let mut directory = data_dir.canonicalize().ok()?;
    for segment in ["themes", &record.id, &record.revision] {
        directory.push(segment);
        let metadata = directory.symlink_metadata().ok()?;
        if !metadata.is_dir() || directory.canonicalize().ok()? != directory {
            return None;
        }
    }
    let mut file = directory;
    for segment in path.split('/') {
        if !path_segment(segment) {
            return None;
        }
        file.push(segment);
        if file.symlink_metadata().ok()?.is_symlink() || file.canonicalize().ok()? != file {
            return None;
        }
    }
    file.is_file().then_some(file)
}

pub(super) async fn asset(
    path: Result<RoutePath<(String, String, String)>, axum::extract::rejection::PathRejection>,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    let not_found = || ApiError::new(ErrorCode::NotFound, "主题资源不存在");
    let RoutePath((id, revision, path)) = path.map_err(|_| not_found())?;
    if path.split('/').any(|segment| {
        !path_segment(segment)
            || matches!(
                segment.to_ascii_lowercase().as_str(),
                "theme.json" | "settings.json"
            )
    }) {
        return Err(not_found());
    }
    let database = context.database();
    let data_dir = database.data_dir().to_owned();
    let content_type = mime_guess::from_path(&path).first_or_octet_stream();
    let bytes = internal(
        database
            .read(move |conn| {
                let theme = theme::read_theme(conn, &id)?
                    .filter(|theme| !theme.builtin && theme.revision == revision);
                Ok(theme
                    .and_then(|theme| package_file(&data_dir, &theme, &path))
                    .and_then(|file| fs::read(file).ok()))
            })
            .await,
    )?
    .ok_or_else(not_found)?;
    Ok((
        [
            (header::CONTENT_TYPE, content_type.essence_str()),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response())
}
