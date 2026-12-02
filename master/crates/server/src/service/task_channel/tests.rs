use super::super::{AgentConfig, AgentResultPayload};
use super::*;
use pikalot_core::{
    node::{NodeMetrics, RegisteredNode},
    storage::Database,
};
use pikalot_protocol::{Envelope, Hello};
use prost::Message;
use std::sync::Arc;
use tokio::{sync::mpsc, task::JoinHandle};

async fn fixture() -> (tempfile::TempDir, Arc<Database>, AgentHub) {
    let dir = tempfile::tempdir().unwrap();
    let database = Arc::new(Database::open(dir.path().join("task.db")).unwrap());
    let hub = AgentHub::with_config(
        database.clone(),
        AgentConfig::default(),
        Arc::new(|| 12_345),
    );
    (dir, database, hub)
}
fn connection(hub: &AgentHub, id: i64, protocol: u32) -> (u64, mpsc::Receiver<OutboundFrame>) {
    let (sender, receiver) = mpsc::channel(8);
    let node = RegisteredNode {
        id,
        uuid: format!("node-{id}"),
        owner_id: 1,
        name: format!("node-{id}"),
        is_new: false,
        ipv4: None,
        ipv6: None,
        use_ipv6_for_region: false,
        uninstall_pending: false,
        last_metrics: None,
    };
    let hello = Hello {
        protocol_version: protocol,
        ..Default::default()
    };
    (
        hub.register_connection(
            &node,
            &hello,
            8000,
            sender,
            CancellationToken::new(),
            hub.now_ms(),
        ),
        receiver,
    )
}
fn request(run_id: u64) -> RunTask {
    RunTask {
        run_id,
        command: "echo fixture".into(),
    }
}
fn result(run_id: u64) -> TaskResult {
    TaskResult {
        run_id,
        success: true,
        exit_code: Some(0),
        output: b"fixture".to_vec(),
        truncated: false,
        duration_ms: 7,
        error_code: None,
        error: None,
    }
}
fn execute(
    hub: &AgentHub,
    node: i64,
    run_id: u64,
    stop: &CancellationToken,
) -> JoinHandle<Option<TaskCompletion>> {
    let (hub, stop) = (hub.clone(), stop.clone());
    tokio::spawn(async move {
        hub.execute_task(node, request(run_id), &stop, Duration::from_secs(5))
            .await
    })
}
async fn dispatched(receiver: &mut mpsc::Receiver<OutboundFrame>, run_id: u64) {
    let frame = tokio::time::timeout(Duration::from_secs(1), receiver.recv())
        .await
        .unwrap()
        .unwrap();
    let payload = Envelope::decode(frame.bytes.as_slice())
        .unwrap()
        .payload
        .unwrap();
    assert!(matches!(payload, Payload::RunTask(value) if value.run_id == run_id));
}
async fn close(database: Arc<Database>, hub: AgentHub) {
    assert!(hub.inner.task_results.pending.lock().unwrap().is_empty());
    drop(hub);
    Arc::into_inner(database).unwrap().close().await.unwrap();
}

#[tokio::test]
async fn p5_task_channel_accepts_only_matching_node_connection_and_run_once() {
    let (_dir, db, hub) = fixture().await;
    let (conn, mut receiver) = connection(&hub, 1, hub.master_protocol_version());
    let (other, _receiver) = connection(&hub, 2, hub.master_protocol_version());
    let stop = CancellationToken::new();
    let task = execute(&hub, 1, 10, &stop);
    dispatched(&mut receiver, 10).await;
    assert!(hub.emit_result(2, other, 0, AgentResultPayload::TaskResult(result(10))));
    assert!(!hub.emit_result(1, conn + 99, 0, AgentResultPayload::TaskResult(result(10))));
    assert!(hub.emit_result(1, conn, 0, AgentResultPayload::TaskResult(result(11))));
    assert_eq!(hub.inner.task_results.pending.lock().unwrap().len(), 1);
    assert!(hub.emit_result(1, conn, 0, AgentResultPayload::TaskResult(result(10))));
    let received = task.await.unwrap().unwrap();
    assert_eq!(received.result.as_ref().unwrap().run_id, 10);
    assert_eq!(received.dispatched_at, 12_345);
    assert_eq!(received.result.unwrap(), result(10));
    let sequence = received.sequence;
    hub.emit_result(1, conn, 0, AgentResultPayload::TaskResult(result(10)));
    assert_eq!(
        hub.inner.task_results.sequence.load(Ordering::SeqCst),
        sequence
    );
    close(db, hub).await;
}

#[tokio::test]
async fn p5_task_channel_unregistration_and_replacement_fail_immediately() {
    let (_dir, db, hub) = fixture().await;
    let (conn, mut receiver) = connection(&hub, 1, hub.master_protocol_version());
    let stop = CancellationToken::new();
    let task = execute(&hub, 1, 1, &stop);
    dispatched(&mut receiver, 1).await;
    hub.unregister_connection(1, "node-1".into(), conn);
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .result,
        Err(CommandError::NodeOffline)
    );
    let (_conn, mut receiver) = connection(&hub, 1, hub.master_protocol_version());
    let task = execute(&hub, 1, 2, &stop);
    dispatched(&mut receiver, 2).await;
    let (_, _receiver) = connection(&hub, 1, hub.master_protocol_version());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .result,
        Err(CommandError::NodeOffline)
    );
    close(db, hub).await;
}

#[tokio::test]
async fn p5_task_channel_offline_mismatch_and_timeout_are_failures() {
    let (_dir, db, hub) = fixture().await;
    let stop = CancellationToken::new();
    let value = hub
        .execute_task(1, request(1), &stop, Duration::from_millis(20))
        .await
        .unwrap();
    assert_eq!(value.result, Err(CommandError::NodeOffline));
    let (_, _receiver) = connection(&hub, 1, hub.master_protocol_version() + 1);
    assert_eq!(
        hub.execute_task(1, request(2), &stop, Duration::from_millis(20))
            .await
            .unwrap()
            .result,
        Err(CommandError::ProtocolMismatch)
    );
    let (_, _receiver) = connection(&hub, 1, hub.master_protocol_version());
    assert_eq!(
        hub.execute_task(1, request(3), &stop, Duration::from_millis(20))
            .await
            .unwrap()
            .result,
        Err(CommandError::Timeout)
    );
    close(db, hub).await;
}

#[tokio::test]
async fn p5_task_channel_cancellation_does_not_send_or_leave_waiters() {
    let (_dir, db, hub) = fixture().await;
    let (_, mut receiver) = connection(&hub, 1, hub.master_protocol_version());
    let stopped = CancellationToken::new();
    stopped.cancel();
    assert!(hub
        .execute_task(1, request(1), &stopped, Duration::from_secs(1))
        .await
        .is_none());
    assert!(receiver.try_recv().is_err());
    let stop = CancellationToken::new();
    let task = execute(&hub, 1, 2, &stop);
    dispatched(&mut receiver, 2).await;
    stop.cancel();
    assert!(task.await.unwrap().is_none());
    close(db, hub).await;
}

#[tokio::test]
async fn p5_task_channel_bounds_output_and_assigns_arrival_sequence() {
    let (_dir, db, hub) = fixture().await;
    let (conn, mut receiver) = connection(&hub, 1, hub.master_protocol_version());
    let stop = CancellationToken::new();
    let first = execute(&hub, 1, 1, &stop);
    dispatched(&mut receiver, 1).await;
    let second = execute(&hub, 1, 2, &stop);
    dispatched(&mut receiver, 2).await;
    let mut invalid = result(1);
    invalid.success = false;
    hub.emit_result(1, conn, 0, AgentResultPayload::TaskResult(invalid));
    let mut invalid = result(1);
    invalid.output = vec![0; 1024 * 1024 + 1];
    hub.emit_result(1, conn, 0, AgentResultPayload::TaskResult(invalid));
    assert_eq!(hub.inner.task_results.pending.lock().unwrap().len(), 2);
    hub.emit_result(1, conn, 0, AgentResultPayload::TaskResult(result(2)));
    hub.emit_result(1, conn, 0, AgentResultPayload::TaskResult(result(1)));
    let first = first.await.unwrap().unwrap();
    let second = second.await.unwrap().unwrap();
    assert!(second.sequence < first.sequence);
    close(db, hub).await;
}

pub(crate) struct TaskTestPeer {
    hub: AgentHub,
    node: i64,
    connection: u64,
    receiver: mpsc::Receiver<OutboundFrame>,
}
impl TaskTestPeer {
    pub(crate) fn connect(hub: &AgentHub, node: i64) -> Self {
        let (connection, receiver) = connection(hub, node, hub.master_protocol_version());
        Self {
            hub: hub.clone(),
            node,
            connection,
            receiver,
        }
    }
    pub(crate) fn report_metrics(&self, metrics: NodeMetrics) {
        assert!(self
            .hub
            .record_metrics(self.node, self.connection, metrics, self.hub.now_ms()));
    }
    pub(crate) async fn next(&mut self) -> RunTask {
        let frame = tokio::time::timeout(Duration::from_secs(2), self.receiver.recv())
            .await
            .unwrap()
            .unwrap();
        match Envelope::decode(frame.bytes.as_slice())
            .unwrap()
            .payload
            .unwrap()
        {
            Payload::RunTask(value) => value,
            _ => panic!("expected task"),
        }
    }
    pub(crate) async fn next_stream(&mut self) -> pikalot_protocol::OpenStream {
        let frame = tokio::time::timeout(Duration::from_secs(2), self.receiver.recv())
            .await
            .unwrap()
            .unwrap();
        match Envelope::decode(frame.bytes.as_slice())
            .unwrap()
            .payload
            .unwrap()
        {
            Payload::OpenStream(value) => value,
            _ => panic!("expected file stream"),
        }
    }
    pub(crate) fn stream_error(&self, error: pikalot_protocol::StreamError) {
        self.hub
            .relays()
            .stream_error(self.node, self.connection, error);
    }
    pub(crate) fn disconnect(&self) {
        self.hub
            .unregister_connection(self.node, format!("node-{}", self.node), self.connection);
    }
    pub(crate) fn reply(&self, result: TaskResult) {
        assert!(self.hub.emit_result(
            self.node,
            self.connection,
            self.hub.now_ms(),
            AgentResultPayload::TaskResult(result)
        ));
    }
}
impl Drop for TaskTestPeer {
    fn drop(&mut self) {
        self.hub
            .unregister_connection(self.node, format!("node-{}", self.node), self.connection);
    }
}
