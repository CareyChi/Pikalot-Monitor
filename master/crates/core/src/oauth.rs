use crate::{
    account::{
        hash_token, random_token_hex, CreatedSession, Role, SessionInfo, SessionUser,
        SESSION_TTL_MS,
    },
    storage::{Database, Result},
};
use rusqlite::{params, Connection, OptionalExtension};
use std::error::Error;

#[derive(Debug)]
pub enum BindingError {
    NotFound,
    AlreadyBound,
    LastBinding,
    Internal(Box<dyn Error + Send + Sync>),
}

pub(crate) fn bindings(connection: &Connection, user_id: i64) -> Result<Vec<String>> {
    let mut statement = connection
        .prepare("SELECT provider FROM oauth_bindings WHERE user_id = ?1 ORDER BY provider")?;
    let rows = statement.query_map([user_id], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub(crate) fn has_binding(connection: &Connection, user_id: i64) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM oauth_bindings WHERE user_id = ?1)",
        [user_id],
        |row| row.get(0),
    )?)
}

pub async fn bind(
    database: &Database,
    user_id: i64,
    provider: String,
    external_id: String,
) -> std::result::Result<(), BindingError> {
    database
        .write(move |transaction| {
            let admin = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM users WHERE id = ?1 AND role = 'admin')",
                [user_id],
                |row| row.get::<_, bool>(0),
            )?;
            if !admin {
                return Ok(Err(BindingError::NotFound));
            }
            let occupied = transaction.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM oauth_bindings WHERE provider = ?1 AND external_id = ?2
                 ) OR EXISTS(
                    SELECT 1 FROM oauth_bindings WHERE user_id = ?3 AND provider = ?1
                 )",
                params![provider, external_id, user_id],
                |row| row.get::<_, bool>(0),
            )?;
            if occupied {
                return Ok(Err(BindingError::AlreadyBound));
            }
            transaction.execute(
                "INSERT INTO oauth_bindings (provider, external_id, user_id) VALUES (?1, ?2, ?3)",
                params![provider, external_id, user_id],
            )?;
            Ok(Ok(()))
        })
        .await
        .map_err(BindingError::Internal)?
}

pub async fn unbind(
    database: &Database,
    user_id: i64,
    provider: String,
) -> std::result::Result<(), BindingError> {
    database
        .write(move |transaction| {
            let bound = transaction.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM oauth_bindings WHERE user_id = ?1 AND provider = ?2
                 )",
                params![user_id, provider],
                |row| row.get::<_, bool>(0),
            )?;
            if !bound {
                return Ok(Err(BindingError::NotFound));
            }
            let would_lock_out = transaction.query_row(
                "SELECT reject_password AND (
                    SELECT count(*) FROM oauth_bindings WHERE user_id = ?1
                 ) = 1 FROM users WHERE id = ?1",
                [user_id],
                |row| row.get::<_, bool>(0),
            )?;
            if would_lock_out {
                return Ok(Err(BindingError::LastBinding));
            }
            transaction.execute(
                "DELETE FROM oauth_bindings WHERE user_id = ?1 AND provider = ?2",
                params![user_id, provider],
            )?;
            Ok(Ok(()))
        })
        .await
        .map_err(BindingError::Internal)?
}

pub async fn login(
    database: &Database,
    provider: String,
    external_id: String,
    client_ip: String,
    now_ms: i64,
) -> Result<Option<CreatedSession>> {
    let token = random_token_hex()?;
    let token_hash = hash_token(&token);
    let csrf_token = random_token_hex()?;
    let expires_at = now_ms + SESSION_TTL_MS;
    database
        .write(move |transaction| {
            let user = transaction
                .query_row(
                    "SELECT u.id, u.username
                     FROM oauth_bindings AS b JOIN users AS u ON u.id = b.user_id
                     WHERE b.provider = ?1 AND b.external_id = ?2 AND u.role = 'admin'",
                    params![provider, external_id],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            let Some((user_id, username)) = user else {
                return Ok(None);
            };
            transaction.execute(
                "INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![token_hash, user_id, csrf_token, client_ip, expires_at],
            )?;
            transaction.execute(
                "UPDATE users SET last_login_at = ?1 WHERE id = ?2",
                params![now_ms, user_id],
            )?;
            Ok(Some(CreatedSession {
                token,
                session: SessionInfo {
                    token_hash,
                    user: SessionUser {
                        id: user_id,
                        username,
                        role: Role::Admin,
                    },
                    csrf_token,
                    ip: client_ip,
                    expires_at,
                },
            }))
        })
        .await
}

#[cfg(test)]
mod tests;
