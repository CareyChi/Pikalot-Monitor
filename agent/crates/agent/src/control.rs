use std::{
    fmt, future,
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use futures_util::{
    stream::{SplitSink, SplitStream},
    SinkExt, StreamExt,
};
use pikalot_protocol::{
    envelope::Payload, EndpointResult, Envelope, Hello, Reject, RejectReason, SwitchEndpoint,
    UninstallStatus,
};
use prost::{encoding, Message as _};
use tokio::{
    net::TcpStream,
    sync::{watch, Notify},
    time::{interval_at, sleep, timeout, timeout_at, Instant, Interval, MissedTickBehavior},
};
use tokio_tungstenite::{
    connect_async_tls_with_config,
    tungstenite::{http::StatusCode, protocol::WebSocketConfig, Error as WsError, Message},
    MaybeTlsStream, WebSocketStream,
};

use crate::{
    config::endpoint,
    downlink::invalid_result,
    lifecycle::AGENT_VERSION,
    queue::{Frame, Queue, Sender},
    tls, AgentError, Config, SendError, SendOutcome,
};

const MAX_FRAME: usize = 2 * 1024 * 1024;
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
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
}

impl Session {
    pub fn master_protocol_version(&self) -> u32 {
        self.master_protocol_version
    }

    pub fn business_enabled(&self) -> bool {
        self.master_protocol_version == self.local_protocol_version
    }

    pub async fn send(&self, payload: Payload) -> Result<SendOutcome, SendError> {
        let basic = match &payload {
            Payload::UpdateResult(_) | Payload::UninstallResult(_) => true,
            Payload::HostInfo(_)
            | Payload::Metrics(_)
            | Payload::PublicIp(_)
            | Payload::ProbeResult(_)
            | Payload::TaskResult(_)
            | Payload::EndpointResult(_)
            | Payload::ConfigData(_)
            | Payload::ConfigSetResult(_)
            | Payload::StreamError(_) => false,
            _ => return Err(SendError::InvalidDirection),
        };
        if !basic && !self.business_enabled() {
            return Err(SendError::ProtocolMismatch);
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
            })
            .await
    }
}

pub async fn run(config: Config, handler: impl ControlHandler) {
    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    run_with_shutdown(config, handler, shutdown_rx).await;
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
    let mut retry = FIRST_RETRY;
    let mut processed_seq = 0;
    let uninstalling = AtomicBool::new(false);
    loop {
        if *shutdown.borrow() {
            return;
        }
        let hello = registration(&config, protocol_version, &config.server, config.tls, false);
        let establish_result = tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown) => return,
            result = establish(hello, config.insecure_tls) => result,
        };
        let error = match establish_result {
            Ok((socket, master_version)) => {
                retry = FIRST_RETRY;
                let queue = Queue::default();
                let session = Session {
                    master_protocol_version: master_version,
                    local_protocol_version: protocol_version,
                    sender: Arc::clone(&queue.sender),
                };
                tracing::info!(master_version, "节点控制连接已建立");
                handler.connected(&session, &config);
                match serve_inner(
                    socket,
                    &session,
                    queue,
                    &mut handler,
                    &mut config,
                    &mut processed_seq,
                    &uninstalling,
                    &mut shutdown,
                )
                .await
                {
                    Ok(End::Shutdown) => return,
                    Ok(End::EndpointReady(_)) => continue,
                    Ok(End::PeerClosed) => "主控关闭控制连接".into(),
                    Err(error) => error,
                }
            }
            Err(error) => error,
        };
        if uninstalling.load(Ordering::Acquire) {
            // 发出 accepted 后服务进程保持运行但不再重连，直到卸载进程停止服务。
            tracing::info!("已接受远程卸载，停止重连并等待服务停止");
            wait_shutdown(&mut shutdown).await;
            return;
        }
        tracing::warn!(
            reason = %error.to_string().replace(config.secret(), "[已隐藏]"),
            retry_secs = retry.as_secs(),
            "节点控制连接中断"
        );
        tokio::select! {
            biased;
            _ = wait_shutdown(&mut shutdown) => return,
            _ = sleep(retry) => {}
        }
        retry = (retry * 2).min(MAX_RETRY);
    }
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

async fn establish(hello: Hello, insecure_tls: bool) -> Result<(Socket, u32), AgentError> {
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

async fn probe_endpoint(hello: Hello, insecure_tls: bool) -> Result<(), AgentError> {
    let (socket, _) = timeout(PROBE_TIMEOUT, establish(hello, insecure_tls)).await??;
    drop(socket);
    Ok(())
}

async fn welcome(stream: &mut Socket) -> Result<u32, AgentError> {
    let mut ping = ping_clock();
    loop {
        tokio::select! {
            message = stream.next() => match message.ok_or("主控在握手期间断开")?? {
                Message::Binary(bytes) => match decode(&bytes)? {
                    Some(Payload::Welcome(welcome)) if welcome.protocol_version > 0 => {
                        return Ok(welcome.protocol_version);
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
        if matches!(tag, 1..=7 | 20..=34) {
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

#[cfg(test)]
async fn serve(
    socket: Socket,
    session: &Session,
    queue: Queue,
    handler: &mut impl ControlHandler,
    config: &mut Config,
    processed_seq: &mut u64,
) -> Result<End, AgentError> {
    let uninstalling = AtomicBool::new(false);
    let (_shutdown_tx, mut shutdown_rx) = watch::channel(false);
    serve_inner(
        socket,
        session,
        queue,
        handler,
        config,
        processed_seq,
        &uninstalling,
        &mut shutdown_rx,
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
    uninstalling: &AtomicBool,
    shutdown: &mut watch::Receiver<bool>,
) -> Result<End, AgentError> {
    let (mut sink, mut stream) = socket.split();
    let pong = Notify::new();
    let end = tokio::select! {
        biased;
        _ = wait_shutdown(shutdown) => Ok(End::Shutdown),
        result = receive(&mut stream, &pong, session, handler, config, processed_seq) => result,
        result = transmit(&mut sink, &pong, &queue, uninstalling) => result,
    };
    drop(queue);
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

async fn receive(
    stream: &mut SplitStream<Socket>,
    pong: &Notify,
    session: &Session,
    handler: &mut impl ControlHandler,
    config: &mut Config,
    processed_seq: &mut u64,
) -> Result<End, AgentError> {
    let mut pending_probe: Option<(SwitchEndpoint, Probe)> = None;
    let mut idle_deadline = Instant::now() + IDLE_TIMEOUT;
    loop {
        tokio::select! {
            biased;
            message = timeout_at(idle_deadline, stream.next()) => {
                idle_deadline = Instant::now() + IDLE_TIMEOUT;
                match message? {
                    Some(Ok(Message::Binary(bytes))) => match decode(&bytes)? {
                        Some(Payload::SwitchEndpoint(request)) => {
                            if session.business_enabled() && request.seq >= *processed_seq {
                                *processed_seq = request.seq;
                                let hello = registration(
                                    config, session.local_protocol_version, &request.address,
                                    request.tls, true,
                                );
                                pending_probe = Some((request, Box::pin(probe_endpoint(hello, config.insecure_tls))));
                            }
                        }
                        Some(payload) => dispatch(payload, session, handler).await?,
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
                    })),
                    Err(error) => {
                        session.send(Payload::EndpointResult(EndpointResult {
                            seq: request.seq, success: false, error: error.to_string(),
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
    uninstalling: &AtomicBool,
) -> Result<End, AgentError> {
    let mut ping = ping_clock();
    loop {
        tokio::select! {
            _ = ping.tick() => timeout(IDLE_TIMEOUT, sink.send(Message::Ping(Default::default()))).await??,
            _ = pong.notified() => timeout(IDLE_TIMEOUT, sink.flush()).await??,
            frame = queue.recv() => {
                timeout(IDLE_TIMEOUT, sink.send(Message::Binary(frame.bytes))).await??;
                if frame.uninstall_accepted {
                    uninstalling.store(true, Ordering::Release);
                }
            }
        }
        tokio::task::consume_budget().await;
    }
}

async fn dispatch(
    payload: Payload,
    session: &Session,
    handler: &mut impl ControlHandler,
) -> Result<(), AgentError> {
    match &payload {
        Payload::Reject(reject) => return Err(Rejected(reject.clone()).into()),
        Payload::Welcome(_) => return Err("控制连接已完成握手".into()),
        Payload::UpdateAgent(_) | Payload::Uninstall(_) => {}
        Payload::ProbeTask(_)
        | Payload::RunTask(_)
        | Payload::ConfigGet(_)
        | Payload::ConfigSet(_)
        | Payload::OpenStream(_)
            if session.business_enabled() => {}
        _ => return Ok(()),
    }
    if let Some(failure) = invalid_result(&payload) {
        session.send(failure).await?;
        return Ok(());
    }
    if !handler.message(session, payload) {
        tracing::debug!("未处理下行消息");
    }
    Ok(())
}

#[cfg(test)]
#[path = "control_tests.rs"]
mod tests;
