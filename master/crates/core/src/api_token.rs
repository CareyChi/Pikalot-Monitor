use crate::{
    account::{self, Role, SessionUser},
    storage::{Database, Result},
};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

const LOOKUP_TOKEN: &str =
    "SELECT t.id, t.user_id, u.username, t.scopes, t.server_ids, t.expires_at
    FROM api_tokens t JOIN users u ON u.id = t.user_id
    WHERE t.token_hash = ?1 AND u.role = 'admin'
      AND (t.expires_at IS NULL OR t.expires_at > ?2)";
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NodeAccess {
    #[default]
    All,
    Only(BTreeSet<i64>),
}

impl NodeAccess {
    pub fn from_ids(ids: &[i64]) -> Self {
        if ids.is_empty() {
            Self::All
        } else {
            Self::Only(ids.iter().copied().collect())
        }
    }

    pub fn allows(&self, id: i64) -> bool {
        match self {
            Self::All => true,
            Self::Only(ids) => ids.contains(&id),
        }
    }

    pub fn allows_all(&self, ids: &[i64]) -> bool {
        ids.iter().all(|&id| self.allows(id))
    }

    pub fn allows_cover(&self, cover: &str, ids: &[i64]) -> bool {
        match self {
            Self::All => true,
            Self::Only(_) => cover == "include" && self.allows_all(ids),
        }
    }
}

#[derive(Clone, Debug)]
pub struct AuthenticatedToken {
    pub id: i64,
    pub token_hash: String,
    pub user: SessionUser,
    pub scopes: Vec<String>,
    pub nodes: NodeAccess,
    pub expires_at: Option<i64>,
}

impl AuthenticatedToken {
    pub fn allows(&self, required: &str) -> bool {
        allows_scope(&self.scopes, required)
    }
}

pub fn allows_scope(scopes: &[String], required: &str) -> bool {
    let wildcard = required
        .rsplit_once(':')
        .map(|(resource, _)| format!("{resource}:*"));
    scopes.iter().any(|scope| {
        scope == "pikalot:*"
            || scope == required
            || wildcard.as_ref().is_some_and(|wildcard| scope == wildcard)
    })
}

fn valid_scope(scope: &str) -> bool {
    if scope == "pikalot:*" {
        return true;
    }
    let mut segments = scope.split(':');
    let (Some("pikalot"), Some(resource), Some(action), None) = (
        segments.next(),
        segments.next(),
        segments.next(),
        segments.next(),
    ) else {
        return false;
    };
    match resource {
        "inventory" => matches!(action, "read" | "delete" | "*"),
        "server" | "cron" => matches!(action, "read" | "write" | "delete" | "exec" | "*"),
        "service" | "alertrule" | "notification" | "notification-group" | "ddns" | "nat" => {
            matches!(action, "read" | "write" | "delete" | "*")
        }
        "admin" => action == "*",
        _ => false,
    }
}

#[derive(Debug, Deserialize)]
pub struct TokenCreate {
    pub name: String,
    pub scopes: Vec<String>,
    #[serde(default)]
    pub server_ids: Vec<i64>,
    #[serde(default = "default_expiry")]
    pub expires_in_days: i64,
}

fn default_expiry() -> i64 {
    90
}

#[derive(Serialize)]
pub struct CreatedToken {
    pub id: i64,
    pub token: String,
}

#[derive(Debug, Serialize)]
pub struct TokenSummary {
    pub id: i64,
    pub name: String,
    pub scopes: Vec<String>,
    pub server_ids: Vec<i64>,
    pub expires_at: Option<i64>,
    pub last_used_at: Option<i64>,
}

#[derive(Debug)]
pub enum TokenError {
    Validation(BTreeMap<String, String>),
    Forbidden,
    NotFound,
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Validation(_) => f.write_str("令牌字段无效"),
            Self::Forbidden => f.write_str("没有令牌操作权限"),
            Self::NotFound => f.write_str("令牌不存在"),
        }
    }
}

impl std::error::Error for TokenError {}

impl TokenCreate {
    fn validate(&mut self) -> Result<()> {
        let mut fields = BTreeMap::new();
        if self.name.trim().is_empty() || self.name.len() > 128 {
            fields.insert("name".into(), "invalid".into());
        }
        if self.scopes.is_empty()
            || self.scopes.len() > 32
            || self.scopes.iter().any(|scope| !valid_scope(scope))
        {
            fields.insert("scopes".into(), "invalid".into());
        }
        if self.server_ids.len() > 1000 || self.server_ids.iter().any(|&id| id <= 0) {
            fields.insert("server_ids".into(), "invalid".into());
        }
        if !(0..=3650).contains(&self.expires_in_days) {
            fields.insert("expires_in_days".into(), "invalid".into());
        }
        if !fields.is_empty() {
            return Err(TokenError::Validation(fields).into());
        }
        self.scopes.sort_unstable();
        self.scopes.dedup();
        self.server_ids.sort_unstable();
        self.server_ids.dedup();
        Ok(())
    }
}

pub async fn create(
    database: &Database,
    user_id: i64,
    mut input: TokenCreate,
    now: i64,
) -> Result<CreatedToken> {
    input.validate()?;
    let random = account::random_token_hex()?;
    let token = format!("pkl_{}", &random[..32]);
    let token_hash = account::hash_token(&token);
    let expires_at = (input.expires_in_days != 0).then(|| now + input.expires_in_days * DAY_MS);
    let id = database
        .write(move |tx| {
            let admin: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM users WHERE id = ?1 AND role = 'admin')",
                [user_id],
                |row| row.get(0),
            )?;
            if !admin {
                return Err(TokenError::Forbidden.into());
            }
            for id in &input.server_ids {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM nodes WHERE id = ?1)",
                    [id],
                    |row| row.get(0),
                )?;
                if !exists {
                    return Err(TokenError::Validation(BTreeMap::from([(
                        "server_ids".into(),
                        "not_found".into(),
                    )]))
                    .into());
                }
            }
            tx.execute(
                "INSERT INTO api_tokens (user_id, name, token_hash, scopes, server_ids, expires_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    user_id,
                    input.name,
                    token_hash,
                    serde_json::to_string(&input.scopes)?,
                    serde_json::to_string(&input.server_ids)?,
                    expires_at
                ],
            )?;
            Ok(tx.last_insert_rowid())
        })
        .await?;
    Ok(CreatedToken { id, token })
}

pub async fn list(database: &Database, user_id: i64) -> Result<Vec<TokenSummary>> {
    database
        .read(move |db| {
            let mut query = db.prepare(
                "SELECT id, name, scopes, server_ids, expires_at, last_used_at
            FROM api_tokens WHERE user_id = ?1 ORDER BY id DESC",
            )?;
            let mut rows = query.query([user_id])?;
            let mut tokens = Vec::new();
            while let Some(row) = rows.next()? {
                tokens.push(TokenSummary {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    scopes: serde_json::from_str(&row.get::<_, String>(2)?)?,
                    server_ids: serde_json::from_str(&row.get::<_, String>(3)?)?,
                    expires_at: row.get(4)?,
                    last_used_at: row.get(5)?,
                });
            }
            Ok(tokens)
        })
        .await
}

fn read_token(row: &Row<'_>) -> rusqlite::Result<(i64, i64, String, String, String, Option<i64>)> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
    ))
}

pub async fn authenticate(
    database: &Database,
    token: &str,
    now: i64,
) -> Result<Option<AuthenticatedToken>> {
    let Some(random) = token.strip_prefix("pkl_") else {
        return Ok(None);
    };
    if random.len() != 32
        || !random
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Ok(None);
    }
    let hash = account::hash_token(token);
    let lookup_hash = hash.clone();
    let exists = database
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM api_tokens t JOIN users u ON u.id = t.user_id
             WHERE t.token_hash = ?1 AND u.role = 'admin'
               AND (t.expires_at IS NULL OR t.expires_at > ?2))",
                params![lookup_hash, now],
                |row| row.get::<_, bool>(0),
            )?)
        })
        .await?;
    if !exists {
        return Ok(None);
    }
    database
        .write(move |tx| {
            let Some((id, user_id, username, scopes, ids, expires_at)) = tx
                .query_row(LOOKUP_TOKEN, params![hash, now], read_token)
                .optional()?
            else {
                return Ok(None);
            };
            let scopes = serde_json::from_str(&scopes)?;
            let ids: Vec<i64> = serde_json::from_str(&ids)?;
            tx.execute(
                "UPDATE api_tokens SET last_used_at = ?2 WHERE id = ?1",
                params![id, now],
            )?;
            Ok(Some(AuthenticatedToken {
                id,
                token_hash: hash,
                user: SessionUser {
                    id: user_id,
                    username,
                    role: Role::Admin,
                },
                scopes,
                nodes: NodeAccess::from_ids(&ids),
                expires_at,
            }))
        })
        .await
}

pub async fn active_expiry(
    database: &Database,
    token: &AuthenticatedToken,
    now: i64,
) -> Result<Option<Option<i64>>> {
    let (id, user_id, hash) = (token.id, token.user.id, token.token_hash.clone());
    database
        .read(move |db| {
            Ok(db
                .query_row(
                    "SELECT t.expires_at FROM api_tokens t JOIN users u ON u.id = t.user_id
            WHERE t.id = ?1 AND t.user_id = ?2 AND t.token_hash = ?3 AND u.role = 'admin'
              AND (t.expires_at IS NULL OR t.expires_at > ?4)",
                    params![id, user_id, hash, now],
                    |row| row.get(0),
                )
                .optional()?)
        })
        .await
}

pub async fn revoke(
    database: &Database,
    user_id: i64,
    token_id: i64,
    completed: impl FnOnce() + Send + 'static,
) -> Result<()> {
    database
        .write_with_completion(move |tx| {
            let result = (|| {
                let removed = tx.execute(
                    "DELETE FROM api_tokens WHERE id = ?1 AND EXISTS
                (SELECT 1 FROM users WHERE id = ?2 AND role = 'admin')",
                    params![token_id, user_id],
                )?;
                if removed == 0 {
                    return Err(TokenError::NotFound.into());
                }
                Ok(())
            })();
            (result, move |committed| {
                if committed {
                    completed();
                }
            })
        })
        .await
}

#[cfg(test)]
mod tests;
