use super::{
    account::AuthContext,
    http::{ApiError, ClientIp, ErrorCode},
};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::{Arc, Mutex},
};
use tokio::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct LoginLocks(Mutex<HashSet<IpAddr>>);

pub(super) struct LoginLock {
    locks: Arc<LoginLocks>,
    ip: IpAddr,
}

impl LoginLocks {
    pub(super) fn try_lock(self: &Arc<Self>, ip: IpAddr) -> Option<LoginLock> {
        let ip = ip.to_canonical();
        self.0.lock().unwrap().insert(ip).then(|| LoginLock {
            locks: self.clone(),
            ip,
        })
    }

    #[cfg(test)]
    pub(super) fn users(&self, ip: IpAddr) -> usize {
        usize::from(self.0.lock().unwrap().contains(&ip.to_canonical()))
    }
}

impl Drop for LoginLock {
    fn drop(&mut self) {
        self.locks.0.lock().unwrap().remove(&self.ip);
    }
}

pub(super) async fn check(context: &AuthContext, client_ip: ClientIp) -> Result<(), ApiError> {
    if context.database().waf().is_manually_blocked(client_ip.0) {
        return Err(ApiError::new(ErrorCode::Blocked, "来源 IP 处于封禁期"));
    }
    Ok(())
}

pub(super) fn limited() -> ApiError {
    ApiError::new(ErrorCode::RateLimited, "认证请求过于频繁，请稍后重试")
}

const HANDSHAKE_WINDOW: Duration = Duration::from_secs(60);
const HANDSHAKE_BURST: usize = 64;
const MAX_HANDSHAKE_SOURCES: usize = 4096;

#[derive(Default)]
pub(super) struct HandshakeLimits(Mutex<HandshakeState>);

#[derive(Default)]
struct HandshakeState {
    sources: HashMap<IpAddr, (Instant, usize)>,
    next_cleanup: Option<Instant>,
}

impl HandshakeLimits {
    pub(super) fn admit(&self, ip: IpAddr, now: Instant) -> bool {
        let mut state = self.0.lock().unwrap();
        if state.next_cleanup.is_none_or(|next| now >= next) {
            state
                .sources
                .retain(|_, (start, _)| now.duration_since(*start) < HANDSHAKE_WINDOW);
            state.next_cleanup = Some(now + HANDSHAKE_WINDOW);
        }
        let ip = ip.to_canonical();
        if let Some((start, count)) = state.sources.get_mut(&ip) {
            if now.duration_since(*start) >= HANDSHAKE_WINDOW {
                *start = now;
                *count = 1;
                return true;
            }
            if *count >= HANDSHAKE_BURST {
                return false;
            }
            *count += 1;
            return true;
        }
        if state.sources.len() >= MAX_HANDSHAKE_SOURCES {
            state
                .sources
                .retain(|_, (start, _)| now.duration_since(*start) < HANDSHAKE_WINDOW);
            if state.sources.len() >= MAX_HANDSHAKE_SOURCES {
                return false;
            }
        }
        state.sources.insert(ip, (now, 1));
        true
    }
}

pub(super) fn database_error(error: Box<dyn std::error::Error + Send + Sync>) -> ApiError {
    tracing::error!(%error, "认证或访问防护数据库错误");
    ApiError::new(ErrorCode::Internal, "主控内部错误")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_rate_is_independent_and_recovers_after_window() {
        let limiter = HandshakeLimits::default();
        let ip = "192.0.2.1".parse().unwrap();
        let other = "192.0.2.2".parse().unwrap();
        let now = Instant::now();
        for _ in 0..HANDSHAKE_BURST {
            assert!(limiter.admit(ip, now));
        }
        assert!(!limiter.admit(ip, now + Duration::from_secs(59)));
        assert!(limiter.admit(other, now + Duration::from_secs(59)));
        assert!(limiter.admit(ip, now + HANDSHAKE_WINDOW));
    }
}
