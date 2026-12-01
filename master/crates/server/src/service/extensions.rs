use super::{
    account::{AdminUser, AuthContext},
    ext_netcard, ext_traffic,
    http::{ok_data, ApiError, ApiJson, ErrorCode},
    snapshot::SnapshotStore,
    theme,
};
use axum::{extract::Path, response::Response, routing::get, Extension, Router};
use pikalot_core::{
    monitoring::{MonitoringEvent, MonitoringEvents},
    storage::{
        migrations::{self, MigrationGroup},
        Database, Result as StorageResult,
    },
    theme::ThemeManifest,
};
use pikalot_ext_api::{MonitoringServiceDeleted, NodeDeleted};
use rusqlite::Connection;
use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;
use tokio::{sync::broadcast::error::RecvError, task::JoinHandle};
use tokio_util::sync::CancellationToken;

pub(crate) fn migration_groups() -> Vec<MigrationGroup> {
    vec![
        migrations::core(),
        MigrationGroup::new(
            pikalot_ext_traffic::HISTORY_TABLE,
            pikalot_ext_traffic::runner(),
        ),
        MigrationGroup::new(
            pikalot_ext_netcard::HISTORY_TABLE,
            pikalot_ext_netcard::runner(),
        ),
    ]
}

#[derive(Clone, Copy)]
enum Module {
    Traffic,
    Netcard,
}

impl Module {
    const ALL: [Self; 2] = [Self::Traffic, Self::Netcard];

    fn parse(name: &str) -> Result<Self, ApiError> {
        match name {
            "traffic" => Ok(Self::Traffic),
            "netcard" => Ok(Self::Netcard),
            _ => Err(ApiError::new(ErrorCode::NotFound, "扩展模块不存在")),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Traffic => "traffic",
            Self::Netcard => "netcard",
        }
    }

    fn enabled(self, connection: &Connection) -> rusqlite::Result<bool> {
        match self {
            Self::Traffic => pikalot_ext_traffic::enabled(connection),
            Self::Netcard => pikalot_ext_netcard::enabled(connection),
        }
    }

    fn matches(self, requires: &[String], optional: &[String]) -> ThemeDependency {
        let declares = |modules: &[String]| modules.iter().any(|module| module == self.name());
        ThemeDependency {
            required: declares(requires),
            optional: declares(optional),
        }
    }

    fn dependency(self, manifest: Option<&ThemeManifest>) -> ThemeDependency {
        manifest.map_or_else(ThemeDependency::default, |theme| {
            self.matches(&theme.requires, &theme.optional)
        })
    }
}

#[derive(Default)]
struct ThemeDependency {
    required: bool,
    optional: bool,
}

impl ThemeDependency {
    fn used(&self) -> bool {
        self.required || self.optional
    }

    fn open(&self, enabled: bool) -> bool {
        enabled && self.used()
    }

    fn validate(&self, enabled: bool) -> Result<(), ApiError> {
        if !enabled && self.required {
            return Err(ApiError::new(ErrorCode::Conflict, "当前主题要求启用该模块"));
        }
        Ok(())
    }
}

pub(super) fn open_modules(
    conn: &Connection,
    manifest: Option<&ThemeManifest>,
) -> StorageResult<Vec<String>> {
    let mut modules = Vec::new();
    for module in Module::ALL {
        if module.dependency(manifest).open(module.enabled(conn)?) {
            modules.push(module.name().to_owned());
        }
    }
    Ok(modules)
}

pub(super) fn missing_required(
    conn: &Connection,
    required: &[String],
) -> StorageResult<Vec<String>> {
    let mut missing = Vec::new();
    for name in required {
        let enabled = match Module::parse(name) {
            Ok(module) => module.enabled(conn)?,
            Err(_) => false,
        };
        if !enabled {
            missing.push(name.clone());
        }
    }
    Ok(missing)
}

pub(super) fn mount(router: Router) -> Router {
    router.route(
        "/api/v1/ext/{module}/module",
        get(read_module).put(write_module),
    )
}

#[derive(Serialize)]
struct ModuleStatus {
    enabled: bool,
    used_by_theme: bool,
}

fn internal<T>(result: StorageResult<T>) -> Result<T, ApiError> {
    result.map_err(|error| {
        tracing::error!(%error, "扩展模块操作失败");
        ApiError::new(ErrorCode::Internal, "扩展模块操作失败")
    })
}

async fn read_module(
    _admin: AdminUser,
    Path(name): Path<String>,
    Extension(context): Extension<AuthContext>,
) -> Result<Response, ApiError> {
    let module = Module::parse(&name)?;
    let status = internal(
        context
            .database()
            .read(move |conn| {
                let tx = conn.unchecked_transaction()?;
                let manifest = theme::active_manifest(&tx)?;
                Ok(ModuleStatus {
                    enabled: module.enabled(&tx)?,
                    used_by_theme: module.dependency(manifest.as_ref()).used(),
                })
            })
            .await,
    )?;
    Ok(ok_data(status))
}

async fn write_module(
    _admin: AdminUser,
    Path(name): Path<String>,
    Extension(snapshot): Extension<SnapshotStore>,
    Extension(traffic): Extension<Arc<ext_traffic::TrafficRecorder>>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Response, ApiError> {
    let module = Module::parse(&name)?;
    let Value::Object(mut fields) = body else {
        return Err(ApiError::new(ErrorCode::BadRequest, "请求体必须是对象"));
    };
    let enabled = match fields.remove("enabled") {
        Some(Value::Bool(enabled)) => enabled,
        value => {
            return Err(ApiError::validation(
                "请检查请求字段",
                [(
                    "enabled".into(),
                    if value.is_none() {
                        "required"
                    } else {
                        "invalid"
                    }
                    .into(),
                )]
                .into(),
            ))
        }
    };
    let status = internal(
        snapshot
            .database()
            .write_with_completion(move |tx| {
                let result = (|| {
                    let manifest = theme::active_manifest(tx)?;
                    let dependency = module.dependency(manifest.as_ref());
                    if let Err(error) = dependency.validate(enabled) {
                        return Ok(Err(error));
                    }
                    match module {
                        Module::Traffic => traffic.set_enabled_in_tx(tx, enabled)?,
                        Module::Netcard => pikalot_ext_netcard::set_enabled(tx, enabled)?,
                    }
                    Ok(Ok(ModuleStatus {
                        enabled,
                        used_by_theme: dependency.used(),
                    }))
                })();
                (result, move |committed| {
                    if matches!(module, Module::Traffic) {
                        traffic.on_enabled_completed(committed);
                    }
                })
            })
            .await,
    )??;
    internal(snapshot.refresh_once().await)?;
    Ok(ok_data(status))
}

pub(super) async fn clean_orphans(database: &Database) -> StorageResult<()> {
    database
        .write(|tx| {
            ext_traffic::clean_orphans(tx)?;
            ext_netcard::clean_orphans(tx)?;
            Ok(())
        })
        .await
}

pub(super) fn start_cleanup(
    database: Arc<Database>,
    events: &MonitoringEvents,
    stop: CancellationToken,
) -> JoinHandle<()> {
    let mut events = events.subscribe();
    tokio::spawn(async move {
        loop {
            let event = tokio::select! {
                biased;
                event = events.recv() => event,
                () = stop.cancelled() => break,
            };
            let result = match event {
                Ok(MonitoringEvent::NodeDeleted(id)) => {
                    database
                        .write(move |tx| {
                            pikalot_ext_traffic::delete_node(tx, NodeDeleted(id))?;
                            pikalot_ext_netcard::delete_node(tx, NodeDeleted(id));
                            Ok(())
                        })
                        .await
                }
                Ok(MonitoringEvent::Deleted(ids)) => {
                    database
                        .write(move |tx| {
                            for id in ids {
                                pikalot_ext_netcard::delete_service(
                                    tx,
                                    MonitoringServiceDeleted(id),
                                )?;
                            }
                            Ok(())
                        })
                        .await
                }
                Ok(_) => continue,
                Err(RecvError::Lagged(_)) => clean_orphans(&database).await,
                Err(RecvError::Closed) => break,
            };
            if let Err(error) = result {
                tracing::error!(%error, "清理扩展模块数据失败");
            }
        }
    })
}

#[cfg(test)]
mod tests;
