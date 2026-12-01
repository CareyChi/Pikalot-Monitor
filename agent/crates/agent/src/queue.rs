use std::{
    collections::VecDeque,
    error::Error,
    fmt,
    sync::{Arc, Mutex},
};

use tokio::sync::{oneshot, Notify};
use tokio_tungstenite::tungstenite::Bytes;

const CAPACITY: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum SendOutcome {
    Queued,
    DroppedMetrics,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SendError {
    Disconnected,
    ProtocolMismatch,
    InvalidDirection,
    FrameTooLarge,
}

impl fmt::Display for SendError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Disconnected => "控制连接已断开",
            Self::ProtocolMismatch => "协议版本不一致",
            Self::InvalidDirection => "不是上行消息",
            Self::FrameTooLarge => "控制连接帧超过 2 MiB",
        })
    }
}

impl Error for SendError {}

pub(crate) struct Frame {
    pub bytes: Bytes,
    pub metrics: bool,
    pub uninstall_accepted: bool,
    pub sent: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
struct State {
    frames: VecDeque<Frame>,
    closed: bool,
}

#[derive(Default)]
pub(crate) struct Sender {
    state: Mutex<State>,
    available: Notify,
    space: Notify,
}

impl Sender {
    pub async fn send(&self, frame: Frame) -> Result<SendOutcome, SendError> {
        loop {
            let space = self.space.notified();
            tokio::pin!(space);
            // 唤醒所有等待者之前先登记，避免错过出队或断线通知。
            space.as_mut().enable();
            {
                let mut state = self.state.lock().unwrap();
                if state.closed {
                    return Err(SendError::Disconnected);
                }
                if state.frames.len() < CAPACITY {
                    state.frames.push_back(frame);
                    self.available.notify_one();
                    return Ok(SendOutcome::Queued);
                }
                if let Some(index) = state.frames.iter().position(|frame| frame.metrics) {
                    state.frames.remove(index);
                    state.frames.push_back(frame);
                    return Ok(SendOutcome::Queued);
                }
                if frame.metrics {
                    return Ok(SendOutcome::DroppedMetrics);
                }
            }
            space.await;
        }
    }
}

#[derive(Default)]
pub(crate) struct Queue {
    pub sender: Arc<Sender>,
}

impl Queue {
    pub async fn recv(&self) -> Frame {
        loop {
            if let Some(frame) = self.sender.state.lock().unwrap().frames.pop_front() {
                self.sender.space.notify_waiters();
                return frame;
            }
            self.sender.available.notified().await;
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let mut state = self.sender.state.lock().unwrap();
        state.closed = true;
        state.frames.clear();
        self.sender.space.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: u8, metrics: bool) -> Frame {
        Frame {
            bytes: vec![value].into(),
            metrics,
            uninstall_accepted: false,
            sent: None,
        }
    }

    #[tokio::test]
    async fn evicts_oldest_metrics_and_waits_when_only_results_remain() {
        let queue = Queue::default();
        for value in 0..CAPACITY as u8 {
            queue.sender.send(frame(value, value < 2)).await.unwrap();
        }
        queue.sender.send(frame(8, false)).await.unwrap();
        queue.sender.send(frame(9, false)).await.unwrap();
        assert_eq!(
            queue.sender.send(frame(10, true)).await,
            Ok(SendOutcome::DroppedMetrics)
        );
        let sender = Arc::clone(&queue.sender);
        let result = sender.send(frame(11, false));
        tokio::pin!(result);
        assert!(futures_util::poll!(&mut result).is_pending());
        assert_eq!(queue.recv().await.bytes.as_ref(), &[2]);
        assert_eq!(result.await, Ok(SendOutcome::Queued));
        for expected in (3..=9).chain([11]) {
            assert_eq!(queue.recv().await.bytes.as_ref(), &[expected]);
        }
    }

    #[tokio::test]
    async fn disconnect_discards_pending_frames_and_releases_waiters() {
        let queue = Queue::default();
        let sender = Arc::clone(&queue.sender);
        for value in 0..CAPACITY as u8 {
            sender.send(frame(value, false)).await.unwrap();
        }
        let pending = sender.send(frame(8, false));
        tokio::pin!(pending);
        assert!(futures_util::poll!(&mut pending).is_pending());
        drop(queue);
        assert_eq!(pending.await, Err(SendError::Disconnected));
        assert!(sender.state.lock().unwrap().frames.is_empty());
        assert_eq!(
            sender.send(frame(9, true)).await,
            Err(SendError::Disconnected)
        );
    }
}
