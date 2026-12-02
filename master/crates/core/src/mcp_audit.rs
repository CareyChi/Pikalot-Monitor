use crate::storage::{Database, Result};
use rusqlite::params;

const RETENTION_MS: i64 = 90 * 86_400_000;
const BATCH_SIZE: usize = 5000;

pub struct Record {
    pub created_at: i64,
    pub user_id: i64,
    pub token_id: i64,
    pub tool: String,
    pub node_id: Option<i64>,
    pub args_sha256: String,
    pub args_summary: String,
    pub error: Option<(String, String)>,
    pub duration_ms: i64,
    pub ip: String,
}

pub async fn append(database: &Database, record: Record) -> Result<()> {
    database.write(move |tx| {
        let summary: String = record.args_summary.chars().take(512).collect();
        let (result, code, message) = match record.error {
            Some((code, message)) => ("error", Some(code), Some(message.chars().take(512).collect::<String>())),
            None => ("ok", None, None),
        };
        tx.execute("INSERT INTO mcp_audit
            (created_at,user_id,token_id,tool,node_id,args_sha256,args_summary,result,error_code,error_message,duration_ms,ip)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![record.created_at,record.user_id,record.token_id,record.tool,record.node_id,
                record.args_sha256,summary,result,code,message,record.duration_ms,record.ip])?;
        Ok(())
    }).await
}

pub async fn cleanup(database: &Database, now: i64, stopped: impl Fn() -> bool) -> Result<usize> {
    let cutoff = now.saturating_sub(RETENTION_MS);
    let mut total = 0;
    while !stopped() {
        let deleted = database
            .write(move |tx| {
                Ok(tx.execute(
                    "DELETE FROM mcp_audit WHERE id IN
                (SELECT id FROM mcp_audit WHERE created_at < ?1 ORDER BY created_at LIMIT 5000)",
                    [cutoff],
                )?)
            })
            .await?;
        total += deleted;
        if deleted < BATCH_SIZE {
            break;
        }
        tokio::task::yield_now().await;
    }
    Ok(total)
}

#[cfg(test)]
mod tests;
