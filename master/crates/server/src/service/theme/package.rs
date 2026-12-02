use super::*;

use axum::extract::{multipart::MultipartError, Multipart, Query};
use serde::Deserialize;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const BUILTIN_ZIP: &[u8] = include_bytes!(env!("DEFAULT_THEME_ZIP"));
pub(super) const IMPORT_DIRECTORY: &str = ".theme-imports";
const IMPORT_PREFIX: &str = ".theme-import-";
const IMPORT_RANDOM_LENGTH: usize = 24;
const IMPORT_LIFETIME: Duration = Duration::from_secs(600);

#[derive(Clone, Default)]
struct Imports(Arc<Mutex<HashMap<String, Staged>>>);

impl Imports {
    fn take(&self, id: &str) -> Result<Staged, ApiError> {
        let staged = self.0.lock().unwrap().remove(id);
        match staged {
            Some(staged) if Instant::now() < staged.expires => return Ok(staged),
            Some(staged) => close_directory(staged.directory),
            None => (),
        }
        Err(ApiError::new(
            ErrorCode::NotFound,
            "待导入的主题包不存在或已过期",
        ))
    }
}

struct Staged {
    directory: tempfile::TempDir,
    root: PathBuf,
    record: ThemeRecord,
    manifest: ThemeManifest,
    settings: Option<PathBuf>,
    hash: [u8; 32],
    expires: Instant,
}

pub(super) fn mount(router: Router) -> Router {
    router
        .merge(
            Router::new()
                .route(
                    "/api/v1/themes/import",
                    post(upload).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
                )
                .route(
                    "/api/v1/themes/import/{import_id}/confirm",
                    post(confirm).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
                )
                .layer(Extension(Imports::default())),
        )
        .route(
            "/api/v1/themes/{id}/export",
            get(export).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/themes/{id}",
            axum::routing::delete(delete).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
}

fn invalid_package(reason: &str) -> ApiError {
    ApiError::validation(reason, [("package".into(), "invalid".into())].into())
}

fn too_large() -> ApiError {
    ApiError::new(ErrorCode::PayloadTooLarge, "主题包超过 20 MB")
}

fn multipart_error(error: MultipartError) -> ApiError {
    if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
        too_large()
    } else {
        ApiError::new(ErrorCode::BadRequest, "无法解析主题包上传请求")
    }
}

async fn upload(
    _auth: ApiAuth,
    Extension(snapshot): Extension<SnapshotStore>,
    Extension(imports): Extension<Imports>,
    multipart: Result<Multipart, axum::extract::multipart::MultipartRejection>,
) -> Result<Response, ApiError> {
    let mut multipart =
        multipart.map_err(|_| ApiError::new(ErrorCode::BadRequest, "无法解析主题包上传请求"))?;
    let mut package = None;
    while let Some(mut field) = multipart.next_field().await.map_err(multipart_error)? {
        if field.name() != Some("package") || package.is_some() {
            return Err(invalid_package("上传须包含一个 package 文件"));
        }
        let name = field
            .file_name()
            .ok_or_else(|| invalid_package("缺少主题包文件名"))?
            .to_owned();
        let mut bytes = Vec::new();
        while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
            if bytes.len() + chunk.len() > PACKAGE_SIZE_LIMIT {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        package = Some((name, bytes));
    }
    let (name, bytes) = package.ok_or_else(|| invalid_package("缺少主题包文件"))?;
    let data_dir = snapshot.database().data_dir().to_owned();
    let staged = internal(
        tokio::task::spawn_blocking(move || stage(&data_dir, &name, &bytes))
            .await
            .map_err(Into::into),
    )??;
    let id = staged.record.id.clone();
    let lookup = id.clone();
    let installed_version = internal(
        snapshot
            .database()
            .read(move |conn| Ok(theme::read_theme(conn, &lookup)?.map(|record| record.version)))
            .await,
    )?;
    let import_id = staged
        .directory
        .path()
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let response = ok_data(json!({
        "import_id": import_id,
        "id": id,
        "name": staged.manifest.name,
        "new_version": staged.record.version,
        "installed_version": installed_version,
        "has_settings": staged.settings.is_some(),
        "builtin": staged.record.builtin,
    }));
    let expires = staged.expires;
    imports.0.lock().unwrap().insert(import_id.clone(), staged);
    let imports = Arc::downgrade(&imports.0);
    tokio::spawn(async move {
        tokio::time::sleep_until(expires).await;
        if let Some(imports) = imports.upgrade() {
            let staged = imports.lock().unwrap().remove(&import_id);
            if let Some(staged) = staged {
                close_directory(staged.directory);
            }
        }
    });
    Ok(response)
}

pub(super) fn cleanup_imports(data_dir: &Path) -> StorageResult<()> {
    let cleanup = || -> io::Result<()> {
        let root = data_dir.join(IMPORT_DIRECTORY);
        match root.symlink_metadata() {
            Ok(metadata) => {
                if !metadata.is_dir()
                    || root.canonicalize()? != data_dir.canonicalize()?.join(IMPORT_DIRECTORY)
                {
                    return Err(io::Error::other("主题导入暂存路径不是普通目录"));
                }
                for entry in fs::read_dir(&root)? {
                    let entry = entry?;
                    if entry.file_type()?.is_dir() {
                        fs::remove_dir_all(entry.path())?;
                    } else {
                        fs::remove_file(entry.path())?;
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error),
        }
        Ok(())
    };
    cleanup().map_err(|error| format!("清理主题导入暂存内容失败: {error}").into())
}

fn stage(data_dir: &Path, name: &str, bytes: &[u8]) -> Result<Staged, ApiError> {
    let imports = data_dir.join(IMPORT_DIRECTORY);
    internal(fs::create_dir_all(&imports).map_err(Into::into))?;
    let directory = internal(
        tempfile::Builder::new()
            .prefix(IMPORT_PREFIX)
            .rand_bytes(IMPORT_RANDOM_LENGTH)
            .tempdir_in(imports)
            .map_err(Into::into),
    )?;
    let mut root = directory.path().join("package");
    internal(fs::create_dir(&root).map_err(Into::into))?;
    match archive::extract(name, bytes, &root) {
        Ok(()) => (),
        Err(archive::ArchiveError::Invalid(reason)) => return Err(invalid_package(reason)),
        Err(archive::ArchiveError::Io(error)) => return internal(Err(error.into())),
    }
    if !root.join("theme.json").is_file() {
        let mut entries = internal(fs::read_dir(&root).map_err(Into::into))?;
        if let (Some(entry), None) = (entries.next(), entries.next()) {
            let entry = internal(entry.map_err(Into::into))?;
            if internal(entry.file_type().map_err(Into::into))?.is_dir() {
                root = entry.path();
            }
        }
    }
    for required in ["theme.json", "index.js", "style.css"] {
        if !root.join(required).is_file() {
            return Err(invalid_package(&format!("主题包缺少 {required}")));
        }
    }
    let manifest_bytes = internal(fs::read(root.join("theme.json")).map_err(Into::into))?;
    let manifest_text =
        String::from_utf8(manifest_bytes).map_err(|_| invalid_package("主题清单须使用 UTF-8"))?;
    let manifest: ThemeManifest = serde_json::from_str(&manifest_text)
        .map_err(|_| invalid_package("主题清单无效或缺少必需字段"))?;
    if !archive::safe_segment(&manifest.id)
        || !archive::safe_segment(&manifest.version)
        || manifest.id.len() > 255
        || manifest.version.len() > 246
        || [&manifest.name, &manifest.author, &manifest.sdk_version]
            .iter()
            .any(|value| value.trim().is_empty())
        || !settings::valid_schema(&manifest.settings_schema, false)
    {
        return Err(invalid_package("主题清单或设置结构无效"));
    }
    let builtin = manifest.id == theme::builtin_theme().id;
    let settings_path = root.join("settings.json");
    let settings = match fs::metadata(&settings_path) {
        Ok(metadata) if metadata.is_file() => {
            let staged_settings = directory.path().join("settings.json");
            internal(fs::rename(settings_path, &staged_settings).map_err(Into::into))?;
            Some(staged_settings)
        }
        Ok(_) => return Err(invalid_package("settings.json 须为普通文件")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return internal(Err(error.into())),
    };
    let hash = internal(archive::content_hash(&root))?;
    let prefix = u32::from_be_bytes(hash[..4].try_into().unwrap());
    let record = ThemeRecord {
        id: manifest.id.clone(),
        version: manifest.version.clone(),
        revision: format!("{}-{prefix:08x}", manifest.version),
        manifest: manifest_text,
        builtin,
        settings: None,
    };
    Ok(Staged {
        directory,
        root,
        record,
        manifest,
        settings,
        hash,
        expires: Instant::now() + IMPORT_LIFETIME,
    })
}

#[derive(Deserialize)]
struct ConfirmBody {
    import_settings: bool,
}

async fn confirm(
    _auth: ApiAuth,
    RoutePath(import_id): RoutePath<String>,
    Extension(snapshot): Extension<SnapshotStore>,
    Extension(imports): Extension<Imports>,
    ApiJson(body): ApiJson<ConfirmBody>,
) -> Result<Response, ApiError> {
    let staged = imports.take(&import_id)?;
    let data_dir = snapshot.database().data_dir().to_owned();
    let (response, refresh) = internal(
        snapshot
            .database()
            .write_with_completion(move |tx| {
                let mut change = Installation::default();
                let result = install(tx, &data_dir, &mut change, staged, body.import_settings);
                (result, move |committed| {
                    let cleanup = if committed {
                        change.previous
                    } else {
                        change.added
                    };
                    if let Some(path) = cleanup {
                        remove_directory(&path);
                    }
                    if let (false, Some(path)) = (committed, change.created_root) {
                        if let Err(error) = fs::remove_dir(path) {
                            tracing::error!(%error, "清理安装目录失败");
                        }
                    }
                })
            })
            .await,
    )??;
    if refresh {
        internal(snapshot.refresh_once().await)?;
    }
    Ok(response)
}

#[derive(Default)]
struct Installation {
    added: Option<PathBuf>,
    previous: Option<PathBuf>,
    created_root: Option<PathBuf>,
}

fn install(
    tx: &Connection,
    data_dir: &Path,
    change: &mut Installation,
    mut staged: Staged,
    import_settings: bool,
) -> StorageResult<Result<(Response, bool), ApiError>> {
    let id = &staged.record.id;
    let existing = theme::read_theme(tx, id)?;
    let builtin = staged.record.builtin;
    if builtin && staged.settings.is_none() {
        return Ok(Err(invalid_package("内置默认主题包没有可导入的设置")));
    }

    let manifest = if builtin {
        let record = existing.as_ref().ok_or("内置主题记录不存在")?;
        parse_manifest(record, &record.manifest).ok_or("内置主题清单损坏")?
    } else {
        staged.manifest
    };
    let wanted = staged
        .settings
        .as_deref()
        .filter(|_| import_settings)
        .map(fs::read)
        .transpose()?;
    let (settings, settings_error) =
        match wanted.map(|bytes| validate_import(&manifest, builtin, &bytes)) {
            Some(Ok(values)) => (Some(values), None),
            Some(Err(reason)) => (None, Some(reason)),
            None => (None, None),
        };
    let settings_imported = settings.is_some();

    if builtin {
        if settings_imported {
            theme::write_theme_settings(tx, id, settings.as_ref())?;
        }
    } else {
        let themes = data_dir.join("themes");
        fs::create_dir_all(&themes)?;
        let root = data_dir.canonicalize()?.join("themes");
        if themes.canonicalize()? != root {
            return Ok(Err(invalid_package("主题目录路径无效")));
        }
        let directory = themes.join(id);
        match fs::create_dir(&directory) {
            Ok(()) => change.created_root = Some(directory.clone()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error.into()),
        }
        if directory.canonicalize()? != root.join(id) {
            return Ok(Err(invalid_package("安装路径与现有主题冲突")));
        }
        let destination = directory.join(&staged.record.revision);
        let same_revision = existing
            .as_ref()
            .is_some_and(|old| old.revision == staged.record.revision);
        if destination.try_exists()? {
            if !same_revision || archive::content_hash(&destination)? != staged.hash {
                return Ok(Err(ApiError::new(ErrorCode::Conflict, "主题修订目录冲突")));
            }
        } else {
            fs::rename(&staged.root, &destination)?;
            change.added = Some(destination);
        }
        staged.record.settings =
            settings.or_else(|| existing.as_ref().and_then(|old| old.settings.clone()));
        theme::upsert_theme(tx, &staged.record)?;
        change.previous = existing
            .filter(|_| !same_revision)
            .map(|old| directory.join(old.revision));
    }
    let refresh = (!builtin || settings_imported) && theme::active_theme_id(tx)? == *id;
    Ok(Ok((
        ok_data(json!({
            "id": id,
            "settings_imported": settings_imported,
            "settings_error": settings_error,
        })),
        refresh,
    )))
}

fn validate_import(
    manifest: &ThemeManifest,
    builtin: bool,
    bytes: &[u8],
) -> Result<Map<String, Value>, String> {
    let values =
        serde_json::from_slice(bytes).map_err(|_| "settings.json 必须为 JSON 对象".to_owned())?;
    settings::validated_values(manifest, builtin, &values).map_err(|fields| {
        format!(
            "主题设置无效：{}",
            fields.into_keys().collect::<Vec<_>>().join("、")
        )
    })
}

#[derive(Deserialize)]
struct ExportQuery {
    #[serde(default)]
    include_settings: bool,
}

async fn export(
    _auth: ApiAuth,
    RoutePath(id): RoutePath<String>,
    Extension(snapshot): Extension<SnapshotStore>,
    query: Result<Query<ExportQuery>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(query) = query.map_err(|_| ApiError::new(ErrorCode::BadRequest, "查询参数无效"))?;
    let data_dir = snapshot.database().data_dir().to_owned();
    // 在数据库写线程读取安装目录，避免导出过程中该修订被覆盖或删除。
    let bytes = internal(
        snapshot
            .database()
            .write(move |tx| {
                let (record, manifest) = match settings::read(tx, &id)? {
                    Ok(theme) => theme,
                    Err(error) => return Ok(Err(error)),
                };
                let values = query.include_settings.then(|| {
                    theme::settings_with_defaults(
                        &manifest.settings_schema,
                        record.settings.as_ref(),
                    )
                });
                let root = if record.builtin {
                    None
                } else {
                    Some(
                        package_file(&data_dir, &record, "theme.json")
                            .ok_or("主题安装目录不存在")?
                            .parent()
                            .unwrap()
                            .to_owned(),
                    )
                };
                Ok(Ok(archive::export_zip(
                    root.as_deref(),
                    BUILTIN_ZIP,
                    values.as_ref(),
                )?))
            })
            .await,
    )??;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"theme.zip\"",
            ),
        ],
        bytes,
    )
        .into_response())
}

async fn delete(
    _auth: ApiAuth,
    RoutePath(id): RoutePath<String>,
    Extension(snapshot): Extension<SnapshotStore>,
) -> Result<StatusCode, ApiError> {
    let data_dir = snapshot.database().data_dir().to_owned();
    internal(snapshot.database().write_with_completion(move |tx| {
        let mut removed = None;
        let result = (|| {
            let Some(record) = theme::read_theme(tx, &id)? else {
                return Ok(Err(ApiError::new(ErrorCode::NotFound, "主题不存在")));
            };
            if record.builtin || theme::active_theme_id(tx)? == id {
                return Ok(Err(ApiError::new(ErrorCode::Conflict, "内置主题或启用中的主题不能删除")));
            }
            let original = data_dir.join("themes").join(&id);
            if original.try_exists()? {
                let temporary = tempfile::tempdir_in(&data_dir)?;
                fs::rename(&original, temporary.path().join("theme"))?;
                removed = Some((original, temporary));
            }
            theme::delete_theme(tx, &id)?;
            Ok(Ok(StatusCode::NO_CONTENT))
        })();
        (result, move |committed| {
            if let Some((original, temporary)) = removed {
                if !committed {
                    if let Err(error) = fs::rename(temporary.path().join("theme"), &original) {
                        let recovery = temporary.keep();
                        tracing::error!(%error, path = %recovery.display(), "恢复主题目录失败");
                        return;
                    }
                }
                close_directory(temporary);
            }
        })
    }).await)?
}

fn close_directory(directory: tempfile::TempDir) {
    if let Err(error) = directory.close() {
        tracing::error!(%error, "清理主题临时目录失败");
    }
}

fn remove_directory(path: &Path) {
    if let Err(error) = fs::remove_dir_all(path) {
        if error.kind() != io::ErrorKind::NotFound {
            tracing::error!(%error, "清理主题修订目录失败");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_import_is_not_found_and_its_directory_is_removed() {
        let data_dir = tempfile::tempdir().unwrap();
        let mut staged = stage(data_dir.path(), "default.zip", BUILTIN_ZIP)
            .ok()
            .unwrap();
        staged.expires = Instant::now();
        let path = staged.directory.path().to_owned();
        let imports = Imports::default();
        imports.0.lock().unwrap().insert("expired".into(), staged);
        assert!(matches!(
            imports.take("expired"),
            Err(ApiError {
                code: ErrorCode::NotFound,
                ..
            })
        ));
        assert!(!path.exists());
        assert!(imports.0.lock().unwrap().is_empty());
    }
}
