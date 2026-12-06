use std::{
    fmt, future,
    pin::Pin,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use pikalot_protocol::{
    envelope::Payload, ConfigData, ConfigErrorCode, ConfigSetResult, ConfigViewData,
    EndpointResult, Envelope, Hello, NodeConfig, Reject, RejectReason, StreamErrorCode, StreamKind,
    SwitchEndpoint, UninstallResult, UninstallStatus, Welcome,
};
use prost::{encoding, Message as _};
use tokio::{
    net::TcpStream,
    sync::{oneshot, watch, Notify},
    task::JoinSet,
    time::{interval_at, sleep, timeout, timeout_at, Instant, Interval, MissedTickBehavior},
};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{http::StatusCode, protocol::WebSocketConfig, Error as WsError, Message},
    MaybeTlsStream, WebSocketStream,
};

use crate::{
    command,
    config::endpoint,
    data_stream,
    downlink::{disabled_result, invalid_result},
    lifecycle::AGENT_VERSION,
    queue::{Frame, Queue, Sender},
    reporting::ProbeIntervals,
    terminal, tls, AgentError, Config, SendError, SendOutcome,
};

const MAX_FRAME: usize = 2 * 1024 * 1024;
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
const PING_PERIOD: Duration = Duration::from_secs(30);
const IDLE_TIMEOUT: Duration = Duration::from_secs(90);
const FIRST_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(30);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Probe = Pin<Box<dyn future::Future<Output = Result<(), AgentError>> + Send>>;

pub trait ControlHandler {
    /// 可克隆会话以启动上报任务。会话仅在本次连接上有效。
    fn connected(&mut self, _session: &Session, _config: &Config) {}

    /// 在连接收发结束后释放本连接所属的任务。
    fn disconnected(&mut self) {}

    /// 已处理的消息返回 true。耗时工作由处理器另行调度。
    fn message(&mut self, _session: &Session, _payload: Payload) -> bool {
        false
    }
}

#[derive(Clone)]
pub struct Session {
    master_protocol_version: u32,
    local_protocol_version: u32,
    sender: Arc<Sender>,
    settings: watch::Sender<NodeConfig>,
    pub(crate) probe_intervals: Arc<Mutex<ProbeIntervals>>,
    update_config: watch::Sender<(String, Vec<String>)>,
    report_update_on_connect: bool,
}

impl Session {
    #[cfg(test)]
    pub(crate) fn for_auto_update_test(
        compatible: bool,
        settings: watch::Sender<NodeConfig>,
    ) -> Self {
        Self::with_test_queue(compatible, settings, &Queue::default())
    }

    #[cfg(test)]
    pub(crate) fn with_test_queue(
        compatible: bool,
        settings: watch::Sender<NodeConfig>,
        queue: &Queue,
    ) -> Self {
        Self {
            master_protocol_version: if compatible { 1 } else { 2 },
            local_protocol_version: 1,
            sender: Arc::clone(&queue.sender),
            settings,
            probe_intervals: Arc::default(),
            update_config: watch::Sender::new(("stable".into(), Vec::new())),
            report_update_on_connect: false,
        }
    }

    pub(crate) fn update_config(&self) -> (String, Vec<String>) {
        self.update_config.borrow().clone()
    }

    pub(crate) fn automatic_update_enabled(&self) -> bool {
        !self.settings.borrow().disable_auto_update
    }

    async fn report_update_state(&self) -> Result<(), SendError> {
        let channel = self.update_config().0;
        self.send(Payload::UpdateState(pikalot_protocol::UpdateState {
            channel,
            automatic: self.automatic_update_enabled(),
        }))
        .await?;
        Ok(())
    }

    pub fn master_protocol_version(&self) -> u32 {
        self.master_protocol_version
    }

    /// 获取当前生效的配置。每次处理新任务时读取。
    pub fn node_config(&self) -> NodeConfig {
        self.settings.borrow().clone()
    }

    pub(crate) fn subscribe_config(&self) -> watch::Receiver<NodeConfig> {
        self.settings.subscribe()
    }

    pub async fn send(&self, payload: Payload) -> Result<SendOutcome, SendError> {
        self.enqueue(payload, None).await
    }

    pub(crate) async fn send_uninstall_accepted(
        &self,
        result: UninstallResult,
        completion: oneshot::Sender<()>,
    ) -> Result<SendOutcome, SendError> {
        self.enqueue(Payload::UninstallResult(result), Some(completion))
            .await
    }

    pub(crate) async fn send_confirmed(&self, payload: Payload) -> Result<(), SendError> {
        let (sent, confirmed) = oneshot::channel();
        self.enqueue(payload, Some(sent)).await?;
        confirmed.await.map_err(|_| SendError::Disconnected)
    }

    async fn enqueue(
        &self,
        payload: Payload,
        sent: Option<oneshot::Sender<()>>,
    ) -> Result<SendOutcome, SendError> {
        match &payload {
            Payload::UpdateResult(_)
            | Payload::UninstallResult(_)
            | Payload::HostInfo(_)
            | Payload::Metrics(_)
            | Payload::PublicIp(_)
            | Payload::ProbeResult(_)
            | Payload::ProbeStats(_)
            | Payload::TaskResult(_)
            | Payload::EndpointResult(_)
            | Payload::ConfigData(_)
            | Payload::ConfigViewData(_)
            | Payload::ConfigSetResult(_)
            | Payload::UpdateState(_)
            | Payload::StreamError(_) => {}
            _ => return Err(SendError::InvalidDirection),
        }
        let metrics = matches!(payload, Payload::Metrics(_));
        let uninstall_accepted = matches!(&payload, Payload::UninstallResult(result)
            if result.status == UninstallStatus::Accepted as i32);
        let envelope = Envelope {
            payload: Some(payload),
        };
        if envelope.encoded_len() > MAX_FRAME {
            return Err(SendError::FrameTooLarge);
        }
        self.sender
            .send(Frame {
                bytes: envelope.encode_to_vec().into(),
                metrics,
                uninstall_accepted,
                sent,
            })
            .await
    }
}

pub async fn run(config: Config, handler: impl ControlHandler) {
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let running = run_with_shutdown(config, handler, shutdown_rx);
    #[cfg(target_os = "linux")]
    {
        let signals = match terminal::ShutdownSignals::install() {
            Ok(signals) => signals,
            Err(error) => {
                tracing::error!(%error, "注册节点退出信号失败");
                return;
            }
        };
        tokio::pin!(running);
        tokio::select! {
            () = &mut running => {}
            () = signals.wait() => {
                shutdown_tx.send_replace(true);
                running.await;
            }
        }
    }
    #[cfg(windows)]
    {
        let _shutdown_tx = shutdown_tx;
        running.await;
    }
}

pub(crate) async fn run_with_shutdown(
    mut config: Config,
    mut handler: impl ControlHandler,
    mut shutdown: watch::Receiver<bool>,
) {
    let protocol_version = include_str!("../../../protocol/VERSION")
        .trim()
        .parse()
        .expect("协议版本文件须为正整数");
    let settings = watch::Sender::new(config.node_config());
    let mut retry = FIRST_RETRY;
    let mut processed_seq = 0;
    let uninstalling = watch::Sender::new(false);
    let mut uninstall_completion = None;
    let mut data_tasks = DataTasks::new();
    loop {
        if *shutdown.borrow() {
            break;
        }
        let hello = registration(&config, protocol_version, &config.server, config.tls, false);
        let establish_result = tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown) => break,
            result = establish(hello, config.insecure_tls) => result,
        };
        let error = match establish_result {
            Ok((socket, welcome)) => {
                let master_version = welcome.protocol_version;
                if let Some(policy) = &welcome.update_policy {
                    if let Err(error) = config.apply_update_policy(policy) {
                        tracing::warn!(%error, "保存节点更新策略失败");
                    }
                    settings.send_replace(config.node_config());
                }
                retry = FIRST_RETRY;
                let queue = Queue::default();
                let session = Session {
                    master_protocol_version: master_version,
                    local_protocol_version: protocol_version,
                    sender: Arc::clone(&queue.sender),
                    settings: settings.clone(),
                    probe_intervals: Arc::default(),
                    update_config: watch::Sender::new((
                        config.channel.clone(),
                        config.github_mirrors.clone(),
                    )),
                    report_update_on_connect: welcome.update_policy.is_some(),
                };
                tracing::info!(master_version, "节点控制连接已建立");
                handler.connected(&session, &config);
                let end = serve_inner(
                    socket,
                    &session,
                    queue,
                    &mut handler,
                    &mut config,
                    &mut processed_seq,
                    &uninstalling,
                    &mut uninstall_completion,
                    &mut shutdown,
                    &mut data_tasks,
                )
                .await;
                if *uninstalling.borrow() && !matches!(end, Ok(End::Shutdown)) {
                    tracing::info!("已接受远程卸载，停止重连并等待服务停止");
                    tokio::select! {
                        _ = wait_shutdown(&mut shutdown) => break,
                        _ = wait_uninstall_completion(&mut uninstall_completion) => {}
                    }
                    uninstalling.send_replace(false);
                    continue;
                }
                match end {
                    Ok(End::Shutdown) => break,
                    Ok(End::EndpointReady(_)) => continue,
                    Ok(End::PeerClosed) => "主控关闭控制连接".into(),
                    Err(error) => error,
                }
            }
            Err(error) => error,
        };
        tracing::warn!(
            reason = %error.to_string().replace(config.secret(), "[已隐藏]"),
            retry_secs = retry.as_secs(),
            "节点控制连接中断"
        );
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown) => break,
            _ = sleep(retry) => {}
        }
        retry = (retry * 2).min(MAX_RETRY);
    }
    data_tasks.shutdown().await;
}

async fn wait_shutdown(shutdown: &mut watch::Receiver<bool>) {
    loop {
        if *shutdown.borrow() {
            return;
        }
        if shutdown.changed().await.is_err() {
            future::pending::<()>().await;
        }
    }
}

fn ping_clock() -> Interval {
    let mut ping = interval_at(Instant::now() + PING_PERIOD, PING_PERIOD);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    ping
}

fn registration(
    config: &Config,
    protocol_version: u32,
    address: &str,
    tls: bool,
    probe: bool,
) -> Hello {
    Hello {
        protocol_version,
        agent_version: AGENT_VERSION.into(),
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        secret: config.secret().into(),
        uuid: config.uuid().into(),
        server_address: address.into(),
        tls,
        force_update_disabled: config.disable_force_update,
        remote_uninstall_disabled: config.disable_remote_uninstall,
        probe,
    }
}

async fn establish(hello: Hello, insecure_tls: bool) -> Result<(Socket, Welcome), AgentError> {
    let url = endpoint(&hello.server_address, hello.tls)?;
    let connector = hello
        .tls
        .then(|| tls::connector(insecure_tls))
        .transpose()?;
    let limits = WebSocketConfig::default()
        .max_frame_size(Some(MAX_FRAME))
        .max_message_size(Some(MAX_FRAME));
    let mut stream = match timeout(
        IDLE_TIMEOUT,
        connect_async_tls_with_config(url, Some(limits), false, connector),
    )
    .await?
    {
        Ok((socket, _)) => socket,
        Err(WsError::Http(response)) if response.status() == StatusCode::FORBIDDEN => {
            return Err("主控拒绝 WebSocket 握手（HTTP 403，封禁）".into());
        }
        Err(error) => return Err(error.into()),
    };
    let bytes = Envelope {
        payload: Some(Payload::Hello(hello)),
    }
    .encode_to_vec();
    if bytes.len() > MAX_FRAME {
        return Err(SendError::FrameTooLarge.into());
    }
    timeout(HELLO_TIMEOUT, stream.send(Message::Binary(bytes.into()))).await??;
    let master_version = timeout(IDLE_TIMEOUT, welcome(&mut stream)).await??;
    Ok((stream, master_version))
}

fn validate_switch(request: &SwitchEndpoint) -> Result<Duration, AgentError> {
    let seconds = request.timeout_secs.unwrap_or(10);
    if !(1..=10).contains(&seconds) {
        return Err("探测超时须为 1–10 秒".into());
    }
    if request
        .request_id
        .is_some_and(|id| !(1..=i64::MAX as u64).contains(&id))
    {
        return Err("request_id 须为 1–i64::MAX".into());
    }
    endpoint(&request.address, request.tls)?;
    Ok(Duration::from_secs(u64::from(seconds)))
}

async fn probe_endpoint(
    hello: Hello,
    insecure_tls: bool,
    duration: Duration,
) -> Result<(), AgentError> {
    let (socket, _) = timeout(duration, establish(hello, insecure_tls))
        .await
        .map_err(|_| "探测连接超时")??;
    drop(socket);
    Ok(())
}

async fn welcome(stream: &mut Socket) -> Result<Welcome, AgentError> {
    let mut ping = ping_clock();
    loop {
        tokio::select! {
            message = stream.next() => match message.ok_or("主控在握手期间断开")?? {
                Message::Binary(bytes) => match decode(&bytes)? {
                    Some(Payload::Welcome(welcome)) if welcome.protocol_version > 0 => {
                        return Ok(welcome);
                    }
                    Some(Payload::Welcome(_)) => return Err("Welcome 协议版本须大于 0".into()),
                    Some(Payload::Reject(reject)) => return Err(Rejected(reject).into()),
                    Some(_) => return Err("握手期间收到非 Welcome 或 Reject 消息".into()),
                    None => {}
                },
                Message::Ping(_) => stream.flush().await?,
                Message::Pong(_) => {}
                Message::Close(_) => {
                    stream.flush().await?;
                    return Err("主控在握手期间关闭连接".into());
                }
                _ => return Err("控制连接需要 Protobuf 二进制帧".into()),
            },
            _ = ping.tick() => stream.send(Message::Ping(Default::default())).await?,
        }
    }
}

#[derive(Debug)]
struct Rejected(Reject);

impl fmt::Display for Rejected {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = match RejectReason::try_from(self.0.reason) {
            Ok(RejectReason::AuthFailed) => "auth_failed",
            Ok(RejectReason::OwnerMismatch) => "owner_mismatch",
            _ => {
                return write!(
                    formatter,
                    "主控拒绝登记（{}）：{}",
                    self.0.reason, self.0.detail
                )
            }
        };
        write!(formatter, "主控拒绝登记（{reason}）：{}", self.0.detail)
    }
}

impl std::error::Error for Rejected {}

fn decode(bytes: &[u8]) -> Result<Option<Payload>, AgentError> {
    // proto3 的 oneof 解码保留最后一个成员，协议帧只允许出现一个已知成员。
    let mut fields = bytes;
    let mut has_payload = false;
    while !fields.is_empty() {
        let (tag, wire) = encoding::decode_key(&mut fields)?;
        if matches!(tag, 1..=7 | 20..=39) {
            if has_payload {
                return Err("Envelope 包含多条消息".into());
            }
            has_payload = true;
        }
        encoding::skip_field(wire, tag, &mut fields, encoding::DecodeContext::default())?;
    }
    Ok(Envelope::decode(bytes)?.payload)
}

enum End {
    PeerClosed,
    Shutdown,
    EndpointReady(EndpointResult),
}

struct DataTasks {
    files: JoinSet<()>,
    terminals: JoinSet<()>,
    commands: JoinSet<()>,
    stop: watch::Sender<bool>,
}

impl DataTasks {
    fn new() -> Self {
        Self {
            files: JoinSet::new(),
            terminals: JoinSet::new(),
            commands: JoinSet::new(),
            stop: watch::Sender::new(false),
        }
    }

    async fn shutdown(&mut self) {
        self.stop.send_replace(true);
        self.files.shutdown().await;
        while self.terminals.join_next().await.is_some() {}
        while self.commands.join_next().await.is_some() {}
    }
}

#[cfg(test)]
async fn serve(
    socket: Socket,
    session: &Session,
    queue: Queue,
    handler: &mut impl ControlHandler,
    config: &mut Config,
    processed_seq: &mut u64,
) -> Result<End, AgentError> {
    let uninstalling = watch::Sender::new(false);
    let (_shutdown_tx, mut shutdown_rx) = watch::channel(false);
    serve_inner(
        socket,
        session,
        queue,
        handler,
        config,
        processed_seq,
        &uninstalling,
        &mut None,
        &mut shutdown_rx,
        &mut DataTasks::new(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn serve_inner(
    socket: Socket,
    session: &Session,
    queue: Queue,
    handler: &mut impl ControlHandler,
    config: &mut Config,
    processed_seq: &mut u64,
    uninstalling: &watch::Sender<bool>,
    uninstall_completion: &mut Option<oneshot::Sender<()>>,
    shutdown: &mut watch::Receiver<bool>,
    data_tasks: &mut DataTasks,
) -> Result<End, AgentError> {
    if session.report_update_on_connect {
        session.report_update_state().await?;
    }
    let (mut sink, mut stream) = socket.split();
    let pong = Notify::new();
    let mut uninstall_rx = uninstalling.subscribe();
    let end = tokio::select! {
        biased;
        _ = wait_shutdown(shutdown) => Ok(End::Shutdown),
        result = receive(&mut stream, &pong, session, handler, config, processed_seq, data_tasks, &mut uninstall_rx) => result,
        result = transmit(&mut sink, &pong, &queue, uninstalling, uninstall_completion) => result,
    };
    drop(queue);
    if matches!(end, Ok(End::Shutdown)) || *uninstalling.borrow() || *data_tasks.stop.borrow() {
        data_tasks.shutdown().await;
        *data_tasks = DataTasks::new();
    }
    handler.disconnected();
    let end = end?;
    match &end {
        End::PeerClosed => timeout(IDLE_TIMEOUT, sink.flush()).await??,
        End::EndpointReady(result) => {
            let bytes = Envelope {
                payload: Some(Payload::EndpointResult(result.clone())),
            }
            .encode_to_vec();
            timeout(IDLE_TIMEOUT, sink.send(Message::Binary(bytes.into()))).await??;
            timeout(IDLE_TIMEOUT, sink.send(Message::Close(None))).await??;
        }
        End::Shutdown => {
            let _ = timeout(Duration::from_secs(2), sink.send(Message::Close(None))).await;
        }
    }
    Ok(end)
}

#[allow(clippy::too_many_arguments)]
async fn receive(
    stream: &mut SplitStream<Socket>,
    pong: &Notify,
    session: &Session,
    handler: &mut impl ControlHandler,
    config: &mut Config,
    processed_seq: &mut u64,
    data_tasks: &mut DataTasks,
    uninstalling: &mut watch::Receiver<bool>,
) -> Result<End, AgentError> {
    let mut pending_probe: Option<(SwitchEndpoint, Probe)> = None;
    let mut idle_deadline = Instant::now() + IDLE_TIMEOUT;
    loop {
        tokio::select! {
            biased;
            _ = uninstalling.changed() => {
                let stopping = *uninstalling.borrow_and_update();
                if stopping {
                    data_tasks.shutdown().await;
                } else if *data_tasks.stop.borrow() {
                    *data_tasks = DataTasks::new();
                }
            }
            _ = data_tasks.files.join_next(), if !data_tasks.files.is_empty() => {}
            _ = data_tasks.terminals.join_next(), if !data_tasks.terminals.is_empty() => {}
            _ = data_tasks.commands.join_next(), if !data_tasks.commands.is_empty() => {}
            message = timeout_at(idle_deadline, stream.next()) => {
                idle_deadline = Instant::now() + IDLE_TIMEOUT;
                match message? {
                    Some(Ok(Message::Binary(bytes))) => match decode(&bytes)? {
                        Some(Payload::SwitchEndpoint(request)) => {
                            if request.seq >= *processed_seq && !*uninstalling.borrow() {
                                let duration = match validate_switch(&request) {
                                    Ok(duration) => duration,
                                    Err(error) => {
                                        session.send(Payload::EndpointResult(EndpointResult {
                                            seq: request.seq, success: false, error: error.to_string(),
                                            request_id: request.request_id,
                                        })).await?;
                                        continue;
                                    }
                                };
                                *processed_seq = request.seq;
                                let hello = registration(
                                    config, session.local_protocol_version, &request.address,
                                    request.tls, true,
                                );
                                pending_probe = Some((request, Box::pin(probe_endpoint(hello, config.insecure_tls, duration))));
                            }
                        }
                        Some(payload) => {
                            let stopping = *uninstalling.borrow();
                            dispatch(payload, session, handler, config, data_tasks, stopping).await?;
                        }
                        None => {}
                    },
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Ping(_))) => pong.notify_one(),
                    Some(Ok(Message::Close(_))) | None => return Ok(End::PeerClosed),
                    Some(Err(error)) => return Err(error.into()),
                    Some(Ok(_)) => return Err("控制连接需要 Protobuf 二进制帧".into()),
                }
            }
            outcome = async {
                match pending_probe.as_mut() {
                    Some((_, probe)) => probe.await,
                    None => future::pending().await,
                }
            } => {
                let (request, _) = pending_probe.take().expect("探测结果须对应迁移请求");
                match outcome.and_then(|()| config.switch_endpoint(request.address, request.tls)) {
                    Ok(()) => return Ok(End::EndpointReady(EndpointResult {
                        seq: request.seq, success: true, error: String::new(),
                        request_id: request.request_id,
                    })),
                    Err(error) => {
                        session.send(Payload::EndpointResult(EndpointResult {
                            seq: request.seq, success: false, error: error.to_string(),
                            request_id: request.request_id,
                        })).await?;
                    }
                }
            }
        }
    }
}

async fn transmit(
    sink: &mut SplitSink<Socket, Message>,
    pong: &Notify,
    queue: &Queue,
    uninstalling: &watch::Sender<bool>,
    uninstall_completion: &mut Option<oneshot::Sender<()>>,
) -> Result<End, AgentError> {
    let mut ping = ping_clock();
    loop {
        tokio::select! {
            _ = wait_uninstall_completion(uninstall_completion) => {
                uninstalling.send_replace(false);
            }
            _ = ping.tick() => timeout(IDLE_TIMEOUT, sink.send(Message::Ping(Default::default()))).await??,
            _ = pong.notified() => timeout(IDLE_TIMEOUT, sink.flush()).await??,
            mut frame = queue.recv() => {
                if frame.uninstall_accepted {
                    // 卸载回报携带对应尝试的完成信号，其余回报使用发送确认。
                    match frame.sent.take() {
                        Some(signal) if !signal.is_closed() => {
                            *uninstall_completion = Some(signal);
                            if !*uninstalling.borrow() {
                                uninstalling.send_replace(true);
                            }
                        }
                        None if !*uninstalling.borrow() => {
                            uninstalling.send_replace(true);
                        }
                        _ => {}
                    }
                }
                timeout(IDLE_TIMEOUT, sink.send(Message::Binary(frame.bytes))).await??;
                if let Some(sent) = frame.sent {
                    let _ = sent.send(());
                }
            }
        }
        tokio::task::consume_budget().await;
    }
}

async fn wait_uninstall_completion(completion: &mut Option<oneshot::Sender<()>>) {
    match completion {
        Some(signal) => signal.closed().await,
        None => future::pending().await,
    }
    *completion = None;
}

async fn dispatch(
    payload: Payload,
    session: &Session,
    handler: &mut impl ControlHandler,
    config: &mut Config,
    data_tasks: &mut DataTasks,
    uninstalling: bool,
) -> Result<(), AgentError> {
    match &payload {
        Payload::Reject(reject) => return Err(Rejected(reject.clone()).into()),
        Payload::Welcome(_) => return Err("控制连接已完成握手".into()),
        Payload::UpdatePolicy(policy) => {
            if let Err(error) = config.apply_update_policy(policy) {
                tracing::warn!(%error, "保存节点更新策略失败");
            } else {
                session.settings.send_replace(config.node_config());
                session
                    .update_config
                    .send_replace((config.channel.clone(), config.github_mirrors.clone()));
            }
            session.report_update_state().await?;
            return Ok(());
        }
        Payload::UpdateAgent(_) | Payload::Uninstall(_) => {}
        Payload::ProbeTask(_)
        | Payload::RunTask(_)
        | Payload::ConfigGet(_)
        | Payload::ConfigView(_)
        | Payload::ConfigSet(_)
        | Payload::OpenStream(_) => {}
        _ => return Ok(()),
    }
    let payload = match payload {
        Payload::OpenStream(request) if request.kind == StreamKind::Terminal as i32 => {
            return terminal::dispatch(
                request,
                session,
                config,
                &mut data_tasks.terminals,
                data_tasks.stop.subscribe(),
            )
            .await;
        }
        payload => payload,
    };

    if let Some(failure) = invalid_result(&payload) {
        if matches!(
            failure,
            Payload::ConfigData(_) | Payload::ConfigSetResult(_)
        ) {
            session.send_confirmed(failure).await?;
        } else {
            session.send(failure).await?;
        }
        return Ok(());
    }
    let disabled = disabled_result(&payload, &session.settings.borrow());
    if let Some(failure) = disabled {
        session.send(failure).await?;
        return Ok(());
    }
    match payload {
        Payload::RunTask(request) => {
            if uninstalling {
                session
                    .send(Payload::TaskResult(command::failed(
                        request.run_id,
                        "节点正在卸载".into(),
                    )))
                    .await?;
            } else {
                command::spawn(
                    &mut data_tasks.commands,
                    session.clone(),
                    request,
                    data_tasks.stop.subscribe(),
                );
            }
        }
        Payload::ConfigGet(request) => {
            let mut result = ConfigData {
                request_id: request.request_id,
                ..Default::default()
            };
            match config.read_node_config() {
                Ok(current) => result.config = Some(current),
                Err(error) => {
                    result.error_code = Some(ConfigErrorCode::ConfigErrorFailed as i32);
                    result.error = Some(error.to_string());
                }
            }
            session.send_confirmed(Payload::ConfigData(result)).await?;
        }
        Payload::ConfigView(request) => {
            let mut result = ConfigViewData {
                request_id: request.request_id,
                ..Default::default()
            };
            if !(1..=i64::MAX as u64).contains(&request.request_id) {
                result.error = "配置读取请求 ID 无效".into();
            } else {
                match config.masked_text() {
                    Ok(mut text) => {
                        let stats = session
                            .probe_intervals
                            .lock()
                            .unwrap()
                            .snapshot(Instant::now(), session.node_config().disable_probe);
                        if let (Some(min), Some(max)) =
                            (stats.min_interval_ms, stats.max_interval_ms)
                        {
                            if !text.ends_with('\n') {
                                text.push('\n');
                            }
                            text.push_str(&format!(
                                "\n# 探测间隔（实测，毫秒）\nprobe_interval_min_ms = {min}\nprobe_interval_max_ms = {max}\n"
                            ));
                        }
                        result.text = text;
                    }
                    Err(error) => result.error = error.to_string(),
                }
            }
            session
                .send_confirmed(Payload::ConfigViewData(result))
                .await?;
        }
        Payload::ConfigSet(request) => {
            let mut result = ConfigSetResult {
                request_id: request.request_id,
                ..Default::default()
            };
            let next = request.config.expect("下发配置已校验");
            match config.set_node_config(next) {
                Ok(()) => {
                    session.settings.send_replace(config.node_config());
                    result.success = true;
                }
                Err(error) => result.error = error.to_string(),
            }
            // 配置回报发送后才继续处理可能关闭本连接的地址迁移。
            session
                .send_confirmed(Payload::ConfigSetResult(result))
                .await?;
        }
        Payload::OpenStream(request) if request.kind == StreamKind::File as i32 => {
            if uninstalling {
                session
                    .send(data_stream::error(
                        request.token,
                        StreamErrorCode::StreamErrorFailed,
                        "节点正在卸载".into(),
                    ))
                    .await?;
            } else {
                data_stream::spawn_file(
                    &mut data_tasks.files,
                    session.clone(),
                    config,
                    request.token,
                );
            }
        }
        payload => {
            if !handler.message(session, payload) {
                tracing::debug!("未处理下行消息");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
