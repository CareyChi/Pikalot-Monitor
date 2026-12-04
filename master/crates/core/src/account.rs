use crate::storage::{Database, Result};
use argon2::{
    password_hash::{
        rand_core::{OsRng, RngCore},
        PasswordHash, SaltString,
    },
    Argon2, PasswordHasher, PasswordVerifier,
};
use rusqlite::{params, ErrorCode as SqliteErrorCode, OptionalExtension};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, error::Error, fmt::Write as _};

/// 会话有效期：1 小时（毫秒）。
pub const SESSION_TTL_MS: i64 = 3_600_000;

/// 新口令最小字符数。
pub const MIN_PASSWORD_LEN: usize = 6;

/// 与 `Argon2::default()` 参数一致的固定哑哈希，用于用户不存在或禁用口令登录时拉齐耗时。
const DUMMY_PASSWORD_HASH: &str =
    "$argon2id$v=19$m=19456,t=2,p=1$AAAAAAAAAAAAAAAAAAAAAA$AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Admin,
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }

    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "admin" => Ok(Self::Admin),
            "member" => Ok(Self::Member),
            _ => Err(format!("未知角色: {value}").into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionUser {
    pub id: i64,
    pub username: String,
    pub role: Role,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub token_hash: String,
    pub user: SessionUser,
    pub csrf_token: String,
    pub ip: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatedSession {
    pub token: String,
    pub session: SessionInfo,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionLookup {
    Valid(SessionInfo),
    /// 会话不存在或已过期。
    InvalidOrExpired,
    /// 会话未过期，但来源 IP 与登录时不一致（视为未登录，不计入限速）。
    IpMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserProfile {
    pub id: i64,
    pub username: String,
    pub role: Role,
    pub server_count: i64,
    pub reject_password: bool,
    pub oauth_bindings: Vec<String>,
}

#[derive(Debug)]
pub enum LoginError {
    /// 用户名不存在、口令错误或已禁用密码登录。
    /// `user_id` 供 M17 区分按 `user:<id>` 或 `unknown_user` 计数，不对外暴露。
    Failed {
        user_id: Option<i64>,
    },
    Internal(Box<dyn Error + Send + Sync>),
}

#[derive(Debug, Default)]
pub struct ProfileUpdate {
    pub old_password: String,
    pub username: Option<String>,
    pub new_password: Option<String>,
    pub reject_password: Option<bool>,
}

#[derive(Debug)]
pub enum ProfileUpdateError {
    Validation(BTreeMap<String, String>),
    UsernameConflict,
    RejectPasswordWithoutOAuth,
    UserNotFound,
    Internal(Box<dyn Error + Send + Sync>),
}

/// 计算令牌的小写十六进制 SHA-256 摘要。
pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

pub fn random_token_hex() -> Result<String> {
    let mut bytes = [0u8; 32];
    OsRng.try_fill_bytes(&mut bytes)?;
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        write!(hex, "{byte:02x}")?;
    }
    Ok(hex)
}

pub fn hash_password(password: &str) -> Result<String> {
    let mut salt = [0u8; 16];
    OsRng.try_fill_bytes(&mut salt)?;
    let salt = SaltString::encode_b64(&salt)?;
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)?
        .to_string())
}

/// 本机管理入口，仅操作既有主数据库中的唯一管理员。
pub fn reset_admin(
    path: &std::path::Path,
    username: Option<&str>,
    password: Option<&str>,
) -> Result<()> {
    if username.is_none() && password.is_none() {
        return Err("至少指定一项账户修改".into());
    }
    if username.is_some_and(|name| name.trim().is_empty()) {
        return Err("管理员用户名不能为空".into());
    }
    if password.is_some_and(|value| value.chars().count() < MIN_PASSWORD_LEN) {
        return Err("密码至少需要 6 个字符".into());
    }
    let hash = password.map(hash_password).transpose()?;
    let mut connection =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;
    let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let count: i64 = tx.query_row(
        "SELECT count(*) FROM users WHERE role = 'admin'",
        [],
        |row| row.get(0),
    )?;
    if count != 1 {
        return Err("主数据库必须存在且仅存在一个管理员".into());
    }
    let id: i64 = tx.query_row("SELECT id FROM users WHERE role = 'admin'", [], |row| {
        row.get(0)
    })?;
    tx.execute(
        "UPDATE users SET username = COALESCE(?1, username),
         password_hash = COALESCE(?2, password_hash),
         reject_password = CASE WHEN ?2 IS NULL THEN reject_password ELSE 0 END WHERE id = ?3",
        params![username, hash, id],
    )?;
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [id])?;
    tx.commit()?;
    Ok(())
}

fn verify_password(password: &str, encoded_hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(encoded_hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

struct VerifiedLogin {
    user_id: i64,
    password_hash: String,
}

async fn verify_login_credentials<G>(
    database: &Database,
    username: &str,
    password: &str,
    begin_verification: impl FnOnce() -> G + Send + 'static,
) -> std::result::Result<VerifiedLogin, LoginError> {
    let lookup_username = username.to_owned();
    let record = database
        .read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT id, password_hash, reject_password OR role <> 'admin'
                     FROM users
                     WHERE username = ?1",
                    [lookup_username],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, bool>(2)?,
                        ))
                    },
                )
                .optional()?)
        })
        .await
        .map_err(LoginError::Internal)?;

    let candidate = password.to_owned();
    tokio::task::spawn_blocking(move || {
        let _verification = begin_verification();
        match record {
            Some((user_id, password_hash, false)) => {
                if verify_password(&candidate, &password_hash) {
                    Ok(VerifiedLogin {
                        user_id,
                        password_hash,
                    })
                } else {
                    Err(LoginError::Failed {
                        user_id: Some(user_id),
                    })
                }
            }
            record => {
                let _ = verify_password(&candidate, DUMMY_PASSWORD_HASH);
                Err(LoginError::Failed {
                    user_id: record.map(|(user_id, _, _)| user_id),
                })
            }
        }
    })
    .await
    .map_err(|error| LoginError::Internal(error.into()))?
}

async fn commit_login_session(
    database: &Database,
    verified: VerifiedLogin,
    client_ip: &str,
    now_ms: i64,
) -> std::result::Result<CreatedSession, LoginError> {
    let token = random_token_hex().map_err(LoginError::Internal)?;
    let token_hash = hash_token(&token);
    let csrf_token = random_token_hex().map_err(LoginError::Internal)?;
    let expires_at = now_ms + SESSION_TTL_MS;
    let ip = client_ip.to_owned();

    let user_id = verified.user_id;
    let expected_hash = verified.password_hash;
    let insert_hash = token_hash.clone();
    let insert_csrf = csrf_token.clone();
    let insert_ip = ip.clone();
    let committed = database
        .write(move |transaction| {
            let row = transaction
                .query_row(
                    "SELECT username, password_hash, role, reject_password
                     FROM users
                     WHERE id = ?1",
                    [user_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, bool>(3)?,
                        ))
                    },
                )
                .optional()?;
            let Some((username, current_hash, role, reject_password)) = row else {
                return Ok(Err(LoginError::Failed { user_id: None }));
            };
            if role != Role::Admin.as_str() || reject_password || current_hash != expected_hash {
                return Ok(Err(LoginError::Failed {
                    user_id: Some(user_id),
                }));
            }
            transaction.execute(
                "INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![insert_hash, user_id, insert_csrf, insert_ip, expires_at],
            )?;
            transaction.execute(
                "UPDATE users SET last_login_at = ?1 WHERE id = ?2",
                params![now_ms, user_id],
            )?;
            Ok(Ok(username))
        })
        .await
        .map_err(LoginError::Internal)?;

    let username = committed?;
    Ok(CreatedSession {
        token,
        session: SessionInfo {
            token_hash,
            user: SessionUser {
                id: user_id,
                username,
                role: Role::Admin,
            },
            csrf_token,
            ip,
            expires_at,
        },
    })
}

/// 用户名与口令登录，成功后创建会话并更新最后登录时间。
pub async fn login(
    database: &Database,
    username: &str,
    password: &str,
    client_ip: &str,
    now_ms: i64,
) -> std::result::Result<CreatedSession, LoginError> {
    let verified = verify_login_credentials(database, username, password, || ()).await?;
    commit_login_session(database, verified, client_ip, now_ms).await
}

/// 在阻塞线程中取得口令校验守卫，并持有到口令计算结束。
pub async fn login_with_permit<G>(
    database: &Database,
    username: &str,
    password: &str,
    client_ip: &str,
    now_ms: i64,
    begin_verification: impl FnOnce() -> G + Send + 'static,
) -> std::result::Result<CreatedSession, LoginError> {
    let verified =
        verify_login_credentials(database, username, password, begin_verification).await?;
    commit_login_session(database, verified, client_ip, now_ms).await
}

/// 按会话令牌查询管理员会话，并校验有效期与来源 IP。
pub async fn authenticate_session(
    database: &Database,
    token: &str,
    client_ip: &str,
    now_ms: i64,
) -> Result<SessionLookup> {
    let token_hash = hash_token(token);
    let lookup_hash = token_hash.clone();
    let row = database
        .read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT s.user_id, s.csrf_token, s.ip, s.expires_at, u.username
                     FROM sessions s
                     JOIN users u ON u.id = s.user_id
                     WHERE s.token_hash = ?1 AND u.role = 'admin'",
                    [lookup_hash],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, String>(4)?,
                        ))
                    },
                )
                .optional()?)
        })
        .await?;

    let Some((user_id, csrf_token, ip, expires_at, username)) = row else {
        return Ok(SessionLookup::InvalidOrExpired);
    };
    if expires_at <= now_ms {
        return Ok(SessionLookup::InvalidOrExpired);
    }
    if ip != client_ip {
        return Ok(SessionLookup::IpMismatch);
    }
    Ok(SessionLookup::Valid(SessionInfo {
        token_hash,
        user: SessionUser {
            id: user_id,
            username,
            role: Role::Admin,
        },
        csrf_token,
        ip,
        expires_at,
    }))
}

/// 将未过期会话的到期时间延至当前时间起 1 小时；已过期或已撤销时返回 None。
pub async fn refresh_session(
    database: &Database,
    token_hash: &str,
    now_ms: i64,
) -> Result<Option<i64>> {
    let token_hash = token_hash.to_owned();
    let new_expires_at = now_ms + SESSION_TTL_MS;
    let updated = database
        .write(move |transaction| {
            Ok(transaction.execute(
                "UPDATE sessions
                 SET expires_at = ?1
                 WHERE token_hash = ?2 AND expires_at > ?3",
                params![new_expires_at, token_hash, now_ms],
            )?)
        })
        .await?;
    Ok((updated == 1).then_some(new_expires_at))
}

/// 只读检查指定管理员登录会话，返回当前到期时间。
pub async fn admin_session_expiry(
    database: &Database,
    token_hash: String,
    user_id: i64,
) -> Result<Option<i64>> {
    database
        .read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT s.expires_at FROM sessions s JOIN users u ON u.id = s.user_id
             WHERE s.token_hash = ?1 AND u.id = ?2 AND u.role = 'admin'",
                    params![token_hash, user_id],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
}

/// 删除当前会话。
pub async fn delete_session(database: &Database, token_hash: &str) -> Result<()> {
    delete_session_with_completion(database, token_hash, || {}).await
}

pub async fn delete_session_with_completion(
    database: &Database,
    token_hash: &str,
    revoked: impl FnOnce() + Send + 'static,
) -> Result<()> {
    let token_hash = token_hash.to_owned();
    database
        .write_with_completion(move |transaction| {
            let result = transaction
                .execute("DELETE FROM sessions WHERE token_hash = ?1", [token_hash])
                .map(|_| ())
                .map_err(Into::into);
            (result, move |committed| {
                if committed {
                    revoked();
                }
            })
        })
        .await
}

/// 读取当前用户的个人信息与名下节点数。
pub async fn get_profile(database: &Database, user_id: i64) -> Result<Option<UserProfile>> {
    database
        .read(move |connection| {
            let record = connection
                .query_row(
                    "SELECT u.id, u.username, u.role, u.reject_password,
                            (SELECT COUNT(*) FROM nodes WHERE owner_id = u.id)
                     FROM users u
                     WHERE u.id = ?1",
                    [user_id],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, bool>(3)?,
                            row.get::<_, i64>(4)?,
                        ))
                    },
                )
                .optional()?;
            match record {
                Some((id, username, role, reject_password, server_count)) => {
                    Ok(Some(UserProfile {
                        id,
                        username,
                        role: Role::parse(&role)?,
                        server_count,
                        reject_password,
                        oauth_bindings: crate::oauth::bindings(connection, id)?,
                    }))
                }
                None => Ok(None),
            }
        })
        .await
}

struct PreparedProfileUpdate {
    user_id: i64,
    verified_password_hash: String,
    username: Option<String>,
    new_password_hash: Option<String>,
    reject_password: Option<bool>,
}

async fn prepare_profile_update(
    database: &Database,
    user_id: i64,
    update: ProfileUpdate,
) -> std::result::Result<PreparedProfileUpdate, ProfileUpdateError> {
    let mut fields = BTreeMap::new();
    if let Some(ref username) = update.username {
        if username.trim().is_empty() {
            fields.insert("username".into(), "empty".into());
        }
    }
    if let Some(ref new_password) = update.new_password {
        if new_password.chars().count() < MIN_PASSWORD_LEN {
            fields.insert("new_password".into(), "too_short".into());
        }
    }

    let current_hash = database
        .read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT password_hash FROM users WHERE id = ?1",
                    [user_id],
                    |row| row.get::<_, String>(0),
                )
                .optional()?)
        })
        .await
        .map_err(ProfileUpdateError::Internal)?;

    let Some(current_hash) = current_hash else {
        return Err(ProfileUpdateError::UserNotFound);
    };

    let old_password = update.old_password;
    let (password_valid, verified_password_hash) = tokio::task::spawn_blocking(move || {
        let valid = verify_password(&old_password, &current_hash);
        (valid, current_hash)
    })
    .await
    .map_err(|error| ProfileUpdateError::Internal(error.into()))?;
    if !password_valid {
        fields.insert("old_password".into(), "invalid".into());
    }
    if !fields.is_empty() {
        return Err(ProfileUpdateError::Validation(fields));
    }

    let new_password_hash = match update.new_password {
        Some(new_password) => Some(
            tokio::task::spawn_blocking(move || hash_password(&new_password))
                .await
                .map_err(|error| ProfileUpdateError::Internal(error.into()))?
                .map_err(ProfileUpdateError::Internal)?,
        ),
        None => None,
    };

    Ok(PreparedProfileUpdate {
        user_id,
        verified_password_hash,
        username: update.username,
        new_password_hash,
        reject_password: update.reject_password,
    })
}

#[cfg(test)]
async fn commit_profile_update(
    database: &Database,
    prepared: PreparedProfileUpdate,
) -> std::result::Result<(), ProfileUpdateError> {
    commit_profile_update_with_completion(database, prepared, || {}).await
}

async fn commit_profile_update_with_completion(
    database: &Database,
    prepared: PreparedProfileUpdate,
    revoked: impl FnOnce() + Send + 'static,
) -> std::result::Result<(), ProfileUpdateError> {
    let PreparedProfileUpdate {
        user_id,
        verified_password_hash,
        username,
        new_password_hash,
        reject_password,
    } = prepared;

    let result = database
        .write_with_completion(move |transaction| {
            let update = || {
                let current = transaction
                    .query_row(
                        "SELECT username, password_hash, reject_password
                     FROM users
                     WHERE id = ?1",
                        [user_id],
                        |row| {
                            Ok((
                                row.get::<_, String>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, bool>(2)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((latest_username, latest_password_hash, latest_reject_password)) = current
                else {
                    return Ok(Err(WriteProfileConflict::UserNotFound));
                };
                if latest_password_hash != verified_password_hash {
                    return Ok(Err(WriteProfileConflict::InvalidOldPassword));
                }

                let next_username = username.unwrap_or(latest_username);
                let next_reject_password = reject_password.unwrap_or(latest_reject_password);
                if next_reject_password && !crate::oauth::has_binding(transaction, user_id)? {
                    return Ok(Err(WriteProfileConflict::RejectPasswordWithoutOAuth));
                }

                let updated = match new_password_hash {
                    Some(password_hash) => transaction.execute(
                        "UPDATE users
                     SET username = ?1, password_hash = ?2, reject_password = ?3
                     WHERE id = ?4",
                        params![next_username, password_hash, next_reject_password, user_id],
                    ),
                    None => transaction.execute(
                        "UPDATE users
                     SET username = ?1, reject_password = ?2
                     WHERE id = ?3",
                        params![next_username, next_reject_password, user_id],
                    ),
                };
                match updated {
                    Ok(0) => Ok(Err(WriteProfileConflict::UserNotFound)),
                    Ok(_) => {
                        transaction
                            .execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?;
                        Ok(Ok(()))
                    }
                    Err(rusqlite::Error::SqliteFailure(error, _))
                        if error.code == SqliteErrorCode::ConstraintViolation =>
                    {
                        Ok(Err(WriteProfileConflict::UsernameConflict))
                    }
                    Err(error) => Err(error.into()),
                }
            };
            let result = update();
            let changed = matches!(result, Ok(Ok(())));
            (result, move |committed| {
                if committed && changed {
                    revoked();
                }
            })
        })
        .await
        .map_err(ProfileUpdateError::Internal)?;

    match result {
        Ok(()) => Ok(()),
        Err(WriteProfileConflict::UsernameConflict) => Err(ProfileUpdateError::UsernameConflict),
        Err(WriteProfileConflict::UserNotFound) => Err(ProfileUpdateError::UserNotFound),
        Err(WriteProfileConflict::RejectPasswordWithoutOAuth) => {
            Err(ProfileUpdateError::RejectPasswordWithoutOAuth)
        }
        Err(WriteProfileConflict::InvalidOldPassword) => {
            let mut fields = BTreeMap::new();
            fields.insert("old_password".into(), "invalid".into());
            Err(ProfileUpdateError::Validation(fields))
        }
    }
}

/// 修改个人资料，成功后在同一事务内撤销该用户全部会话。
pub async fn update_profile(
    database: &Database,
    user_id: i64,
    update: ProfileUpdate,
) -> std::result::Result<(), ProfileUpdateError> {
    update_profile_with_completion(database, user_id, update, || {}).await
}

pub async fn update_profile_with_completion(
    database: &Database,
    user_id: i64,
    update: ProfileUpdate,
    revoked: impl FnOnce() + Send + 'static,
) -> std::result::Result<(), ProfileUpdateError> {
    let prepared = prepare_profile_update(database, user_id, update).await?;
    commit_profile_update_with_completion(database, prepared, revoked).await
}

enum WriteProfileConflict {
    UsernameConflict,
    UserNotFound,
    InvalidOldPassword,
    RejectPasswordWithoutOAuth,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{initialize, migrations, open_read_only, InitOptions, MAIN_DB_FILENAME};

    fn setup_db() -> (tempfile::TempDir, std::path::PathBuf, Database) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(MAIN_DB_FILENAME);
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:8008",
                agent_tls: false,
                site_name: "测试站点",
                admin_user: "admin",
                password: Some("secret123"),
            },
        )
        .unwrap();
        let db = Database::open(path.clone()).unwrap();
        (dir, path, db)
    }

    #[test]
    fn explain_query_plans_use_indexes_without_scan() {
        let (_dir, path, db) = setup_db();
        let conn = open_read_only(&path).unwrap();
        let queries = [
            (
                "session_auth",
                "EXPLAIN QUERY PLAN
                 SELECT s.user_id, s.csrf_token, s.ip, s.expires_at, u.username
                 FROM sessions s
                 JOIN users u ON u.id = s.user_id
                 WHERE s.token_hash = ?1 AND u.role = 'admin'",
            ),
            (
                "user_by_username",
                "EXPLAIN QUERY PLAN
                 SELECT id, password_hash, reject_password OR role <> 'admin'
                 FROM users
                 WHERE username = ?1",
            ),
            (
                "revoke_user_sessions",
                "EXPLAIN QUERY PLAN
                 DELETE FROM sessions WHERE user_id = ?1",
            ),
            (
                "profile_with_server_count",
                "EXPLAIN QUERY PLAN
                 SELECT u.id, u.username, u.role, u.reject_password,
                        (SELECT COUNT(*) FROM nodes WHERE owner_id = u.id)
                 FROM users u
                 WHERE u.id = ?1",
            ),
        ];
        for (name, sql) in queries {
            let mut stmt = conn.prepare(sql).unwrap();
            let details: Vec<String> = stmt
                .query_map(["fixture"], |row| row.get::<_, String>(3))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert!(
                !details.is_empty(),
                "{name} should produce query plan lines"
            );
            for detail in &details {
                assert!(
                    !detail.contains("SCAN"),
                    "{name} used SCAN instead of index: {detail}"
                );
            }
        }
        drop(conn);
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async { db.close().await.unwrap() });
    }

    #[test]
    fn legacy_member_cannot_log_in_or_authenticate_existing_session() {
        let (_dir, _path, db) = setup_db();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let now = 1_700_000_000_000i64;
                let ip = "192.0.2.10";
                let token = "legacy-member-session";
                let member_id = db
                    .write(move |tx| {
                        tx.execute(
                            "INSERT INTO users (username, password_hash, role, agent_secret)
                             SELECT 'legacy', password_hash, 'member', ?1
                             FROM users WHERE username = 'admin'",
                            ["legacy-agent-secret"],
                        )?;
                        let member_id = tx.last_insert_rowid();
                        tx.execute(
                            "INSERT INTO sessions (token_hash, user_id, csrf_token, ip, expires_at)
                             VALUES (?1, ?2, 'legacy-csrf', ?3, ?4)",
                            params![hash_token(token), member_id, ip, now + SESSION_TTL_MS],
                        )?;
                        Ok(member_id)
                    })
                    .await
                    .unwrap();

                assert!(matches!(
                    login(&db, "legacy", "secret123", ip, now).await,
                    Err(LoginError::Failed { user_id: Some(id) }) if id == member_id
                ));
                assert_eq!(
                    authenticate_session(&db, token, ip, now).await.unwrap(),
                    SessionLookup::InvalidOrExpired
                );
                assert_eq!(session_count(&db, member_id).await, 1);

                let admin = login(&db, "admin", "secret123", ip, now).await.unwrap();
                assert_eq!(
                    authenticate_session(&db, &admin.token, ip, now)
                        .await
                        .unwrap(),
                    SessionLookup::Valid(admin.session)
                );
                db.close().await.unwrap();
            });
    }

    #[test]
    fn session_lifecycle_and_profile_update() {
        let (_dir, _path, db) = setup_db();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let now = 1_700_000_000_000i64;
                let created = login(&db, "admin", "secret123", "192.0.2.10", now)
                    .await
                    .unwrap();
                assert_eq!(created.token.len(), 64);
                assert_eq!(created.session.token_hash.len(), 64);
                assert_eq!(created.session.csrf_token.len(), 64);
                assert_eq!(created.session.expires_at, now + SESSION_TTL_MS);

                // IP 一致且未过期 -> 有效
                let lookup = authenticate_session(&db, &created.token, "192.0.2.10", now + 1000)
                    .await
                    .unwrap();
                assert!(matches!(lookup, SessionLookup::Valid(_)));

                // IP 不一致 -> IpMismatch
                let mismatch = authenticate_session(&db, &created.token, "192.0.2.11", now + 1000)
                    .await
                    .unwrap();
                assert_eq!(mismatch, SessionLookup::IpMismatch);

                // 过期 -> InvalidOrExpired
                let expired =
                    authenticate_session(&db, &created.token, "192.0.2.10", now + SESSION_TTL_MS)
                        .await
                        .unwrap();
                assert_eq!(expired, SessionLookup::InvalidOrExpired);

                // 未过期续期成功，已过期续期返回 None
                let extended = refresh_session(&db, &created.session.token_hash, now + 60_000)
                    .await
                    .unwrap();
                assert_eq!(extended, Some(now + 60_000 + SESSION_TTL_MS));
                let cannot_extend = refresh_session(
                    &db,
                    &created.session.token_hash,
                    now + 60_000 + SESSION_TTL_MS,
                )
                .await
                .unwrap();
                assert_eq!(cannot_extend, None);

                // 修改口令后撤销全部会话
                update_profile(
                    &db,
                    created.session.user.id,
                    ProfileUpdate {
                        old_password: "secret123".into(),
                        new_password: Some("newpass456".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                let revoked = authenticate_session(&db, &created.token, "192.0.2.10", now + 61_000)
                    .await
                    .unwrap();
                assert_eq!(revoked, SessionLookup::InvalidOrExpired);

                // 旧口令失效，新口令可用
                assert!(matches!(
                    login(&db, "admin", "secret123", "192.0.2.10", now + 62_000).await,
                    Err(LoginError::Failed { user_id: Some(_) })
                ));
                let second = login(&db, "admin", "newpass456", "192.0.2.10", now + 62_000)
                    .await
                    .unwrap();
                delete_session(&db, &second.session.token_hash)
                    .await
                    .unwrap();
                assert_eq!(
                    authenticate_session(&db, &second.token, "192.0.2.10", now + 63_000)
                        .await
                        .unwrap(),
                    SessionLookup::InvalidOrExpired
                );

                db.close().await.unwrap();
            });
    }

    #[test]
    fn dummy_password_hash_matches_default_argon2_params() {
        let dummy = PasswordHash::new(DUMMY_PASSWORD_HASH).unwrap();
        let sample_encoded = hash_password("probe").unwrap();
        let sample = PasswordHash::new(&sample_encoded).unwrap();
        assert_eq!(dummy.algorithm, sample.algorithm);
        assert_eq!(dummy.version, sample.version);
        assert_eq!(
            argon2::Params::try_from(&dummy).unwrap(),
            argon2::Params::try_from(&sample).unwrap()
        );
        assert!(!verify_password("secret123", DUMMY_PASSWORD_HASH));
    }

    async fn session_count(db: &Database, user_id: i64) -> i64 {
        db.read(move |conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
                [user_id],
                |row| row.get::<_, i64>(0),
            )?)
        })
        .await
        .unwrap()
    }

    #[test]
    fn login_rechecks_user_before_inserting_session() {
        let (_dir, _path, db) = setup_db();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let now = 1_700_000_000_000i64;

                // 1. 校验后改密再写会话 -> 登录失败且无会话
                let verified = verify_login_credentials(&db, "admin", "secret123", || ())
                    .await
                    .unwrap();
                let admin_id = verified.user_id;
                update_profile(
                    &db,
                    admin_id,
                    ProfileUpdate {
                        old_password: "secret123".into(),
                        new_password: Some("rotated123".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                assert!(matches!(
                    commit_login_session(&db, verified, "192.0.2.10", now).await,
                    Err(LoginError::Failed {
                        user_id: Some(id)
                    }) if id == admin_id
                ));
                assert_eq!(session_count(&db, admin_id).await, 0);

                // 2. 校验后改名再写会话 -> 登录成功且响应带最新用户名
                let verified = verify_login_credentials(&db, "admin", "rotated123", || ())
                    .await
                    .unwrap();
                update_profile(
                    &db,
                    admin_id,
                    ProfileUpdate {
                        old_password: "rotated123".into(),
                        username: Some("admin_renamed".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                let created = commit_login_session(&db, verified, "192.0.2.10", now + 1000)
                    .await
                    .unwrap();
                assert_eq!(created.session.user.username, "admin_renamed");
                delete_session(&db, &created.session.token_hash)
                    .await
                    .unwrap();

                // 3. 校验后禁用口令登录再写会话 -> 登录失败且无会话
                let verified = verify_login_credentials(&db, "admin_renamed", "rotated123", || ())
                    .await
                    .unwrap();
                db.write(move |tx| {
                    tx.execute(
                        "UPDATE users SET reject_password = 1 WHERE id = ?1",
                        [admin_id],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
                assert!(matches!(
                    commit_login_session(&db, verified, "192.0.2.10", now + 2000).await,
                    Err(LoginError::Failed {
                        user_id: Some(id)
                    }) if id == admin_id
                ));
                assert_eq!(session_count(&db, admin_id).await, 0);

                // 4. 校验后删除用户再写会话 -> 登录失败而非内部错误
                db.write(move |tx| {
                    tx.execute(
                        "UPDATE users SET reject_password = 0 WHERE id = ?1",
                        [admin_id],
                    )?;
                    Ok(())
                })
                .await
                .unwrap();
                let verified = verify_login_credentials(&db, "admin_renamed", "rotated123", || ())
                    .await
                    .unwrap();
                db.write(move |tx| {
                    tx.execute("DELETE FROM users WHERE id = ?1", [admin_id])?;
                    Ok(())
                })
                .await
                .unwrap();
                assert!(matches!(
                    commit_login_session(&db, verified, "192.0.2.10", now + 3000).await,
                    Err(LoginError::Failed { user_id: None })
                ));
                assert_eq!(session_count(&db, admin_id).await, 0);

                db.close().await.unwrap();
            });
    }

    #[test]
    fn update_profile_rechecks_password_and_merges_fields() {
        let (_dir, _path, db) = setup_db();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let now = 1_700_000_000_000i64;
                let admin_id = login(&db, "admin", "secret123", "192.0.2.10", now)
                    .await
                    .unwrap()
                    .session
                    .user
                    .id;

                // 1. 校验后他人改密，再提交改资料 -> 拒绝且新密码未被覆盖
                let stale_update = prepare_profile_update(
                    &db,
                    admin_id,
                    ProfileUpdate {
                        old_password: "secret123".into(),
                        new_password: Some("stale_override".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                update_profile(
                    &db,
                    admin_id,
                    ProfileUpdate {
                        old_password: "secret123".into(),
                        new_password: Some("concurrent_pass".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                match commit_profile_update(&db, stale_update).await {
                    Err(ProfileUpdateError::Validation(fields)) => {
                        assert_eq!(
                            fields.get("old_password").map(String::as_str),
                            Some("invalid")
                        );
                    }
                    other => panic!("期望 old_password 校验失败，实际: {other:?}"),
                }
                assert!(matches!(
                    login(&db, "admin", "stale_override", "192.0.2.10", now + 1000).await,
                    Err(LoginError::Failed { user_id: Some(_) })
                ));
                let after_concurrent =
                    login(&db, "admin", "concurrent_pass", "192.0.2.10", now + 1000)
                        .await
                        .unwrap();
                delete_session(&db, &after_concurrent.session.token_hash)
                    .await
                    .unwrap();

                // 2. 两个请求分别改用户名与改密码交错 -> 不互相回滚
                let rename_req = prepare_profile_update(
                    &db,
                    admin_id,
                    ProfileUpdate {
                        old_password: "concurrent_pass".into(),
                        username: Some("admin_merged".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                let password_req = prepare_profile_update(
                    &db,
                    admin_id,
                    ProfileUpdate {
                        old_password: "concurrent_pass".into(),
                        new_password: Some("final_pass999".into()),
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
                commit_profile_update(&db, rename_req).await.unwrap();
                commit_profile_update(&db, password_req).await.unwrap();

                let profile = get_profile(&db, admin_id).await.unwrap().unwrap();
                assert_eq!(profile.username, "admin_merged");
                let final_login = login(
                    &db,
                    "admin_merged",
                    "final_pass999",
                    "192.0.2.10",
                    now + 2000,
                )
                .await
                .unwrap();
                assert_eq!(final_login.session.user.username, "admin_merged");

                db.close().await.unwrap();
            });
    }
}

#[cfg(test)]
mod oauth_tests;
