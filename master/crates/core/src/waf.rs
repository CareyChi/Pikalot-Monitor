use crate::storage::{Database, Result};
use rusqlite::{params, Connection};
use serde::Serialize;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, RwLock},
};

pub const LOGIN_COOLDOWN_MS: i64 = 10_000;
const MAX_COOLDOWNS: usize = 4096;

#[derive(Clone, Default)]
pub struct AccessGuard(Arc<RwLock<State>>);

#[derive(Default)]
struct State {
    manual: HashMap<IpAddr, i64>,
    cooldowns: HashMap<IpAddr, i64>,
    next_cleanup: i64,
}

impl State {
    fn expire(&mut self, now_ms: i64) {
        if now_ms >= self.next_cleanup {
            self.cooldowns
                .retain(|_, &mut start| now_ms < start.saturating_add(LOGIN_COOLDOWN_MS));
            self.next_cleanup = now_ms.saturating_add(LOGIN_COOLDOWN_MS);
        }
    }
}

impl AccessGuard {
    pub(crate) fn load(connection: &Connection) -> Result<Self> {
        let guard = Self::default();
        guard.reload_manual(connection)?;
        Ok(guard)
    }

    pub(crate) fn reload_manual(&self, connection: &Connection) -> Result<()> {
        // 空库、旧版主库和独立历史库在迁移前没有新版封禁表。
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('waf_records') WHERE name = 'blocked_at')",
            [],
            |row| row.get(0),
        )?;
        if !exists {
            return Ok(());
        }
        let mut statement = connection.prepare("SELECT ip, blocked_at FROM waf_records")?;
        let mut rows = statement.query([])?;
        let mut manual = HashMap::new();
        while let Some(row) = rows.next()? {
            let ip = row.get::<_, String>(0)?.parse::<IpAddr>()?.to_canonical();
            let timestamp = row.get::<_, i64>(1)?;
            manual
                .entry(ip)
                .and_modify(|at: &mut i64| *at = (*at).max(timestamp))
                .or_insert(timestamp);
        }
        self.0.write().unwrap().manual = manual;
        Ok(())
    }

    pub fn is_manually_blocked(&self, ip: IpAddr) -> bool {
        self.0
            .read()
            .unwrap()
            .manual
            .contains_key(&ip.to_canonical())
    }

    pub fn login_limited(&self, ip: IpAddr, now_ms: i64) -> bool {
        let ip = ip.to_canonical();
        let mut state = self.0.write().unwrap();
        state.expire(now_ms);
        if let Some(&start) = state.cooldowns.get(&ip) {
            if now_ms < start.saturating_add(LOGIN_COOLDOWN_MS) {
                return true;
            }
            state.cooldowns.remove(&ip);
        }
        if state.cooldowns.len() >= MAX_COOLDOWNS {
            state
                .cooldowns
                .retain(|_, &mut start| now_ms < start.saturating_add(LOGIN_COOLDOWN_MS));
            return state.cooldowns.len() >= MAX_COOLDOWNS;
        }
        false
    }

    pub fn record_login_failure(&self, ip: IpAddr, now_ms: i64) {
        let ip = ip.to_canonical();
        let mut state = self.0.write().unwrap();
        state.expire(now_ms);
        if state.manual.contains_key(&ip) {
            return;
        }
        if state
            .cooldowns
            .get(&ip)
            .is_some_and(|start| now_ms < start.saturating_add(LOGIN_COOLDOWN_MS))
        {
            return;
        }
        state.cooldowns.remove(&ip);
        if state.cooldowns.len() < MAX_COOLDOWNS {
            state.cooldowns.insert(ip, now_ms);
        }
    }

    fn block(&self, ips: &[IpAddr], now_ms: i64) {
        let mut state = self.0.write().unwrap();
        for &ip in ips {
            state.manual.entry(ip).or_insert(now_ms);
            state.cooldowns.remove(&ip);
        }
    }

    fn unblock(&self, ips: &[IpAddr]) {
        let mut state = self.0.write().unwrap();
        for ip in ips {
            state.manual.remove(ip);
            state.cooldowns.remove(ip);
        }
    }

    pub fn list_records(&self, now_ms: i64, limit: usize, offset: usize) -> RecordPage {
        let mut state = self.0.write().unwrap();
        state
            .cooldowns
            .retain(|_, &mut start| now_ms < start.saturating_add(LOGIN_COOLDOWN_MS));
        let mut items = state
            .manual
            .iter()
            .map(|(ip, &blocked_at)| Record {
                ip: *ip,
                kind: "manual",
                reason: "manual",
                blocked_at,
                expires_at: None,
            })
            .chain(state.cooldowns.iter().map(|(ip, &blocked_at)| Record {
                ip: *ip,
                kind: "login_cooldown",
                reason: "login_failed",
                blocked_at,
                expires_at: Some(blocked_at.saturating_add(LOGIN_COOLDOWN_MS)),
            }))
            .collect::<Vec<_>>();
        drop(state);
        items.sort_unstable_by(|a, b| b.blocked_at.cmp(&a.blocked_at).then(a.ip.cmp(&b.ip)));
        let total = items.len();
        let items = items.into_iter().skip(offset).take(limit).collect();
        RecordPage { total, items }
    }
}

#[derive(Debug, Serialize)]
pub struct Record {
    pub ip: IpAddr,
    pub kind: &'static str,
    pub reason: &'static str,
    pub blocked_at: i64,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct RecordPage {
    pub total: usize,
    pub items: Vec<Record>,
}

pub async fn block_ips(database: &Database, ips: Vec<IpAddr>, now_ms: i64) -> Result<()> {
    block_ips_with_completion(database, ips, now_ms, |_| {}).await
}

pub async fn block_ips_with_completion(
    database: &Database,
    ips: Vec<IpAddr>,
    now_ms: i64,
    complete: impl FnOnce(&[IpAddr]) + Send + 'static,
) -> Result<()> {
    let ips: Vec<_> = ips.into_iter().map(|ip| ip.to_canonical()).collect();
    let guard = database.waf().clone();
    database.write_with_completion(move |transaction| {
        let result = (|| {
            let mut statement = transaction.prepare(
                "INSERT INTO waf_records (ip, blocked_at) VALUES (?1, ?2) ON CONFLICT(ip) DO NOTHING",
            )?;
            for ip in &ips {
                statement.execute(params![ip.to_string(), now_ms])?;
            }
            Ok(())
        })();
        (result, move |committed| {
            if committed {
                guard.block(&ips, now_ms);
                complete(&ips);
            }
        })
    }).await
}

pub async fn unblock_ips(database: &Database, ips: Vec<IpAddr>) -> Result<()> {
    let ips: Vec<_> = ips.into_iter().map(|ip| ip.to_canonical()).collect();
    let guard = database.waf().clone();
    database
        .write_with_completion(move |transaction| {
            let result = (|| {
                let mut statement = transaction.prepare("DELETE FROM waf_records WHERE ip = ?1")?;
                for ip in &ips {
                    statement.execute([ip.to_string()])?;
                }
                Ok(())
            })();
            (result, move |committed| {
                if committed {
                    guard.unblock(&ips);
                }
            })
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::migrations;

    #[tokio::test]
    async fn cooldown_is_fixed_and_never_persisted_or_global() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let db = Database::open(path.clone()).unwrap();
        db.migrate(vec![migrations::core()]).await.unwrap();
        let ip: IpAddr = "192.0.2.1".parse().unwrap();
        let other = "192.0.2.2".parse().unwrap();
        db.waf().record_login_failure(ip, 1_000);
        db.waf().record_login_failure(ip, 9_000);
        assert!(db.waf().login_limited(ip, 10_999));
        assert!(!db.waf().is_manually_blocked(ip));
        assert!(!db.waf().login_limited(other, 10_999));
        let page = db.waf().list_records(10_999, 100, 0);
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].expires_at, Some(11_000));
        assert!(!db.waf().login_limited(ip, 11_000));
        assert_eq!(db.waf().list_records(11_000, 100, 0).total, 0);
        db.waf().record_login_failure(ip, 12_000);
        db.close().await.unwrap();
        let db = Database::open(path).unwrap();
        assert!(!db.waf().login_limited(ip, 12_001));
    }

    #[tokio::test]
    async fn manual_blocks_persist_and_unblock_clears_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let db = Database::open(path.clone()).unwrap();
        db.migrate(vec![migrations::core()]).await.unwrap();
        let ip = "192.0.2.1".parse().unwrap();
        db.waf().record_login_failure(ip, 1_000);
        block_ips(&db, vec![ip], 2_000).await.unwrap();
        block_ips(&db, vec![ip], 3_000).await.unwrap();
        assert!(db.waf().is_manually_blocked(ip));
        let record = db.waf().list_records(4_000, 100, 0).items.pop().unwrap();
        assert_eq!(record.kind, "manual");
        assert_eq!(record.blocked_at, 2_000);
        assert_eq!(record.expires_at, None);
        db.close().await.unwrap();
        let db = Database::open(path).unwrap();
        assert!(db.waf().is_manually_blocked(ip));
        unblock_ips(&db, vec![ip]).await.unwrap();
        assert!(!db.waf().is_manually_blocked(ip));
        assert!(!db.waf().login_limited(ip, 4_000));
        db.waf().record_login_failure(ip, 5_000);
        unblock_ips(&db, vec![ip]).await.unwrap();
        assert!(!db.waf().login_limited(ip, 5_001));
    }

    #[test]
    fn temporary_state_is_bounded_and_expiry_restores_admission() {
        let guard = AccessGuard::default();
        for n in 0..MAX_COOLDOWNS {
            let ip = IpAddr::V4(std::net::Ipv4Addr::from(0xc0000000 + n as u32));
            guard.record_login_failure(ip, 1_000);
        }
        let other = "198.51.100.1".parse().unwrap();
        assert!(guard.login_limited(other, 1_001));
        assert_eq!(guard.list_records(1_001, 1, 0).total, MAX_COOLDOWNS);
        assert!(!guard.login_limited(other, 11_000));
        assert_eq!(guard.list_records(11_000, 1, 0).total, 0);
    }
}
