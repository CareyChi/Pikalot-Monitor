use std::{io, net::SocketAddr, time::Duration};

use tokio::time::{timeout_at, Instant};
use uuid::Uuid;

use super::{resolve, AgentError};

#[cfg(any(target_os = "linux", test))]
mod packet;

#[cfg(target_os = "linux")]
#[path = "icmp/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "icmp/windows.rs"]
mod platform;

const COUNT: usize = 5;
const TIMEOUT: Duration = Duration::from_secs(20);
const PAYLOAD_LEN: usize = 18;

pub(super) async fn probe(target: &str) -> Result<Duration, AgentError> {
    let deadline = Instant::now() + TIMEOUT;
    let address = timeout_at(deadline, resolve(target, 0))
        .await
        .map_err(|_| "ICMP 目标解析超时")?
        .map_err(|error| format!("ICMP 目标解析失败：{error}"))?;
    platform::run(address, deadline, Uuid::new_v4()).await
}

fn payload(token: Uuid, sequence: usize) -> [u8; PAYLOAD_LEN] {
    let mut data = [0; PAYLOAD_LEN];
    data[..16].copy_from_slice(token.as_bytes());
    data[16..].copy_from_slice(&(sequence as u16).to_be_bytes());
    data
}

fn same_source(expected: SocketAddr, actual: SocketAddr) -> bool {
    expected.ip() == actual.ip()
        && match (expected, actual) {
            (SocketAddr::V6(expected), SocketAddr::V6(actual)) => {
                expected.scope_id() == 0 || expected.scope_id() == actual.scope_id()
            }
            _ => true,
        }
}

fn permission_error(error: io::Error, platform: &str) -> AgentError {
    if error.kind() == io::ErrorKind::PermissionDenied {
        format!("ICMP 权限不足（{platform}）：{error}").into()
    } else {
        error.into()
    }
}

#[derive(Default)]
struct Replies {
    delays: [Option<Duration>; COUNT],
    error: Option<AgentError>,
}

impl Replies {
    fn record(&mut self, sequence: usize, delay: Duration, received: Instant, deadline: Instant) {
        if received < deadline {
            self.delays[sequence].get_or_insert(delay);
        }
    }

    fn failure(&mut self, error: AgentError) {
        self.error.get_or_insert(error);
    }

    fn finish(self) -> Result<Duration, AgentError> {
        let (total, count) = self
            .delays
            .into_iter()
            .flatten()
            .fold((Duration::ZERO, 0), |(total, count), delay| {
                (total + delay, count + 1)
            });
        if count == 0 {
            Err(self
                .error
                .unwrap_or_else(|| "ICMP 未收到回应（超时）".into()))
        } else {
            Ok(total / count)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn averages_only_distinct_replies_before_deadline() {
        let start = Instant::now();
        let deadline = start + TIMEOUT;
        let mut replies = Replies::default();
        replies.record(0, Duration::from_millis(2), start, deadline);
        replies.record(0, Duration::from_millis(20), start, deadline);
        replies.record(2, Duration::from_millis(4), start, deadline);
        replies.record(3, Duration::from_millis(9), deadline, deadline);
        replies.failure("网络不可达".into());
        assert_eq!(replies.finish().unwrap(), Duration::from_millis(3));
    }

    #[test]
    fn reports_timeout_and_permission_denial() {
        let deadline = Instant::now();
        let mut replies = Replies::default();
        replies.record(0, Duration::from_millis(1), deadline, deadline);
        assert_eq!(
            replies.finish().unwrap_err().to_string(),
            "ICMP 未收到回应（超时）"
        );
        let mut replies = Replies::default();
        replies.failure(permission_error(
            io::ErrorKind::PermissionDenied.into(),
            "需要 CAP_NET_RAW",
        ));
        let error = replies.finish().unwrap_err().to_string();
        assert!(error.contains("权限不足"));
        assert!(error.contains("CAP_NET_RAW"));
        assert!(
            permission_error(io::ErrorKind::NetworkUnreachable.into(), "需要 CAP_NET_RAW")
                .is::<io::Error>()
        );
    }
}
