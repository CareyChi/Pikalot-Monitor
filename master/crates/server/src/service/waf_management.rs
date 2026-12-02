use super::{
    account::{ApiAuth, AuthContext, TokenAccess},
    agent::AgentHub,
    http::{ok_data, ApiError, ApiJson, ClientIp, ErrorCode},
    presence::Presence,
    rate_limit::database_error,
};
use axum::{
    extract::RawQuery,
    http::StatusCode,
    response::Response,
    routing::{get, post},
    Extension, Router,
};
use pikalot_core::{storage::Database, waf};
use serde_json::Value;
use std::net::IpAddr;

pub(super) async fn is_manually_blocked(
    database: &Database,
    ip: IpAddr,
) -> pikalot_core::storage::Result<bool> {
    database
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM waf_records WHERE ip = ?1 AND block_identifier = 'manual')",
                [ip.to_string()],
                |row| row.get(0),
            )?)
        })
        .await
}

pub(super) fn mount(router: Router) -> Router {
    router
        .route(
            "/api/v1/online-users/batch-block",
            post(block).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/waf",
            get(list).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
        .route(
            "/api/v1/waf/batch-unblock",
            post(unblock).layer(Extension(TokenAccess(&["pikalot:admin:*"]))),
        )
}

fn invalid(field: &str) -> ApiError {
    ApiError::validation("参数无效", [(field.into(), "invalid".into())].into())
}

fn parse_ips(body: &Value) -> Result<Vec<IpAddr>, ApiError> {
    body.get("ips")
        .and_then(Value::as_array)
        .filter(|ips| !ips.is_empty())
        .and_then(|ips| {
            ips.iter()
                .map(|ip| Some(ip.as_str()?.parse::<IpAddr>().ok()?.to_canonical()))
                .collect()
        })
        .ok_or_else(|| invalid("ips"))
}

async fn block(
    _auth: ApiAuth,
    Extension(auth): Extension<AuthContext>,
    Extension(client_ip): Extension<ClientIp>,
    Extension(presence): Extension<Presence>,
    Extension(hub): Extension<AgentHub>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    let ips = parse_ips(&body)?;
    if ips.iter().any(|ip| *ip == client_ip.0.to_canonical()) {
        return Err(ApiError::new(
            ErrorCode::Conflict,
            "不能封禁当前请求的来源地址",
        ));
    }
    let now_ms = auth.now_ms();
    auth.database()
        .write_with_completion(move |tx| {
            let result = (|| {
                let mut statement = tx.prepare(
                    "INSERT INTO waf_records (ip, block_identifier, last_reason, last_blocked_at)
                     VALUES (?1, 'manual', 'manual', ?2)
                     ON CONFLICT (ip, block_identifier) DO UPDATE SET
                        last_blocked_at = max(last_blocked_at, excluded.last_blocked_at)",
                )?;
                for ip in &ips {
                    statement.execute(rusqlite::params![ip.to_string(), now_ms])?;
                }
                Ok(())
            })();
            (result, move |committed| {
                if committed {
                    presence.remove_ips(&ips);
                    hub.disconnect_ips(&ips);
                }
            })
        })
        .await
        .map_err(database_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unblock(
    _auth: ApiAuth,
    Extension(auth): Extension<AuthContext>,
    ApiJson(body): ApiJson<Value>,
) -> Result<StatusCode, ApiError> {
    waf::unblock_ips(auth.database(), parse_ips(&body)?)
        .await
        .map_err(database_error)?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) fn page_value(
    query: &str,
    field: &str,
    default: i64,
    range: std::ops::RangeInclusive<i64>,
) -> Result<i64, ApiError> {
    let mut values = query.split('&').filter_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (key == field).then_some(value)
    });
    match values.next() {
        None => Ok(default),
        Some(value) => value
            .parse()
            .ok()
            .filter(|value| range.contains(value) && values.next().is_none())
            .ok_or_else(|| invalid(field)),
    }
}

async fn list(
    _auth: ApiAuth,
    Extension(auth): Extension<AuthContext>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let query = query.as_deref().unwrap_or_default();
    let limit = page_value(query, "limit", 25, 1..=100)?;
    let offset = page_value(query, "offset", 0, 0..=i64::MAX)?;
    let page = waf::list_records(auth.database(), limit, offset)
        .await
        .map_err(database_error)?;
    Ok(ok_data(page))
}

#[cfg(test)]
mod tests;
