use super::{AgentHub, CommandError, OutboundFrame};
use pikalot_protocol::{envelope::Payload, RunTask, TaskResult};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};
use tokio::{
    sync::oneshot,
    time::{timeout_at, Instant},
};
use tokio_util::sync::CancellationToken;

type Key = (i64, u64, u64);
#[derive(Default)]
pub(super) struct TaskReplies {
    pending: Mutex<HashMap<Key, oneshot::Sender<Reply>>>,
    sequence: AtomicU64,
}
struct Reply {
    sequence: u64,
    result: Result<TaskResult, CommandError>,
}
#[derive(Debug)]
pub(crate) struct TaskCompletion {
    pub dispatched_at: i64,
    pub sequence: u64,
    pub result: Result<TaskResult, CommandError>,
}
struct Pending<'a> {
    replies: &'a TaskReplies,
    key: Key,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.replies.pending.lock().unwrap().remove(&self.key);
    }
}
impl TaskReplies {
    fn reply(&self, result: Result<TaskResult, CommandError>) -> Reply {
        Reply {
            sequence: self.sequence.fetch_add(1, Ordering::SeqCst) + 1,
            result,
        }
    }
    pub(super) fn deliver(&self, node: i64, connection: u64, result: TaskResult) {
        if result.output.len() > 1024 * 1024
            || result.success != (result.exit_code == Some(0) && result.error_code.is_none())
        {
            return;
        }
        if let Some(sender) =
            self.pending
                .lock()
                .unwrap()
                .remove(&(node, connection, result.run_id))
        {
            let _ = sender.send(self.reply(Ok(result)));
        }
    }
    pub(super) fn disconnected(&self, node: i64, connection: u64) {
        let mut pending = self.pending.lock().unwrap();
        let keys: Vec<_> = pending
            .keys()
            .filter(|(n, c, _)| *n == node && *c == connection)
            .copied()
            .collect();
        for key in keys {
            let sender = pending.remove(&key).unwrap();
            let _ = sender.send(self.reply(Err(CommandError::NodeOffline)));
        }
    }
}

impl AgentHub {
    pub(crate) async fn execute_task(
        &self,
        node: i64,
        request: RunTask,
        stop: &CancellationToken,
        limit: Duration,
    ) -> Option<TaskCompletion> {
        if stop.is_cancelled() {
            return None;
        }
        let dispatched_at = self.now_ms();
        let run_id = request.run_id;
        let replies = &self.inner.task_results;
        let finish = |reply: Reply| TaskCompletion {
            dispatched_at,
            sequence: reply.sequence,
            result: reply.result,
        };
        let active = {
            let state = self.inner.hub_state.read().unwrap();
            state
                .connections
                .get(&node)
                .map(|connection| (connection.conn_id, connection.close.clone()))
        };
        let Some((connection, closed)) = active else {
            return Some(finish(replies.reply(Err(CommandError::NodeOffline))));
        };
        let (sender, bytes) =
            match self.prepare_command(node, Payload::RunTask(request), Some(connection)) {
                Ok(value) => value,
                Err(error) => return Some(finish(replies.reply(Err(error)))),
            };
        let key = (node, connection, run_id);
        let (tx, rx) = oneshot::channel();
        replies.pending.lock().unwrap().insert(key, tx);
        let _pending = Pending { replies, key };
        let deadline = Instant::now() + limit;
        let sent = tokio::select! {
            biased;
            ()=stop.cancelled()=>return None,
            ()=closed.cancelled()=>Err(CommandError::NodeOffline),
            result=timeout_at(deadline,sender.send(OutboundFrame{bytes,flushed:None}))=>match result {
                Ok(Ok(()))=>Ok(()),Ok(Err(_))=>Err(CommandError::SendFailed),Err(_)=>Err(CommandError::Timeout)
            },
        };
        if let Err(error) = sent {
            return Some(finish(replies.reply(Err(error))));
        }
        let result = tokio::select! {
            biased;
            ()=stop.cancelled()=>return None,
            result=rx=>match result {
                Ok(reply)=>reply,
                Err(_)=>replies.reply(Err(CommandError::NodeOffline)),
            },
            ()=closed.cancelled()=>replies.reply(Err(CommandError::NodeOffline)),
            ()=tokio::time::sleep_until(deadline)=>replies.reply(Err(CommandError::Timeout)),
        };
        Some(finish(result))
    }
}

#[cfg(test)]
#[path = "task_channel/tests.rs"]
pub(crate) mod tests;
