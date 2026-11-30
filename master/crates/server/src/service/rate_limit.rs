use super::{
    account::AuthContext,
    http::{ApiError, ClientIp, ErrorCode},
};
use pikalot_core::waf;
use std::{
    collections::HashMap,
    net::IpAddr,
    sync::{Arc, Mutex},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

#[derive(Default)]
pub(super) struct LoginLocks(Mutex<HashMap<IpAddr, LoginLockEntry>>);

#[derive(Default)]
struct LoginLockEntry {
    mutex: Arc<AsyncMutex<()>>,
    users: usize,
}

struct LoginLockLease {
    locks: Arc<LoginLocks>,
    ip: IpAddr,
}

pub(super) struct LoginLock {
    _guard: OwnedMutexGuard<()>,
    _lease: LoginLockLease,
}

impl LoginLocks {
    pub(super) async fn lock(self: &Arc<Self>, ip: IpAddr) -> LoginLock {
        let mutex = {
            let mut locks = self.0.lock().unwrap();
            let entry = locks.entry(ip).or_default();
            entry.users += 1;
            entry.mutex.clone()
        };
        // 排队期间也持有登记，取消时和持锁结束时走同一清理路径。
        let lease = LoginLockLease {
            locks: self.clone(),
            ip,
        };
        LoginLock {
            _guard: mutex.lock_owned().await,
            _lease: lease,
        }
    }

    #[cfg(test)]
    pub(super) fn users(&self, ip: IpAddr) -> usize {
        self.0
            .lock()
            .unwrap()
            .get(&ip)
            .map_or(0, |entry| entry.users)
    }
}

impl Drop for LoginLockLease {
    fn drop(&mut self) {
        let mut locks = self.locks.0.lock().unwrap();
        let entry = locks.get_mut(&self.ip).unwrap();
        entry.users -= 1;
        if entry.users == 0 {
            locks.remove(&self.ip);
        }
    }
}

pub(super) async fn check(context: &AuthContext, client_ip: ClientIp) -> Result<(), ApiError> {
    if waf::is_blocked(
        context.database(),
        &client_ip.0.to_string(),
        context.now_ms(),
    )
    .await
    .map_err(database_error)?
    {
        return Err(ApiError::new(ErrorCode::Blocked, "来源 IP 处于封禁期"));
    }
    Ok(())
}

pub(super) fn database_error(error: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    tracing::error!(%error, "操作认证失败记录时发生数据库错误");
    ApiError::new(ErrorCode::Internal, "主控内部错误")
}
