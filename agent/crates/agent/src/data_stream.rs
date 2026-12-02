use std::time::Duration;

use pikalot_protocol::{envelope::Payload, StreamError, StreamErrorCode};
use tokio::{net::TcpStream, task::JoinSet, time::timeout};
use tokio_tungstenite::{
    connect_async_tls_with_config, tungstenite::protocol::WebSocketConfig, MaybeTlsStream,
    WebSocketStream,
};

use crate::{config::endpoint, tls, AgentError, Config, Session};

pub(crate) type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn error(token: String, code: StreamErrorCode, detail: String) -> Payload {
    Payload::StreamError(StreamError {
        token,
        code: code as i32,
        detail,
    })
}

pub(crate) async fn report_failed(session: &Session, token: String, cause: &AgentError) {
    let _ = session
        .send(error(
            token,
            StreamErrorCode::StreamErrorFailed,
            cause.to_string(),
        ))
        .await;
}

pub(crate) fn spawn_file(
    tasks: &mut JoinSet<()>,
    session: Session,
    config: &Config,
    token: String,
) {
    let connection = Connection::new(config);
    tasks.spawn(async move {
        if let Err(error) = spawn(connection, &token, crate::file_management::serve).await {
            report_failed(&session, token, &error).await;
        }
    });
}

pub(crate) struct Connection {
    control_url: Result<String, AgentError>,
    tls: bool,
    insecure_tls: bool,
}

impl Connection {
    pub(crate) fn new(config: &Config) -> Self {
        Self {
            control_url: endpoint(&config.server, config.tls),
            tls: config.tls,
            insecure_tls: config.insecure_tls,
        }
    }
}

/// 分派方完成本机检查后传入已准备好的会话处理器。只向调用方返回连接建立错误。
pub(crate) async fn spawn(
    connection: Connection,
    token: &str,
    serve: impl AsyncFnOnce(Socket) -> Result<(), AgentError>,
) -> Result<(), AgentError> {
    let socket = connect(connection, token, None).await?;
    if serve(socket).await.is_err() {
        tracing::debug!("节点数据连接异常结束");
    }
    Ok(())
}

pub(crate) async fn connect(
    connection: Connection,
    token: &str,
    limits: Option<WebSocketConfig>,
) -> Result<Socket, AgentError> {
    let control_url = connection.control_url?;
    let base = control_url
        .strip_suffix("/agent/v1/ws")
        .expect("对接地址包含控制连接路径");
    let url = format!("{base}/agent/v1/stream/{token}");
    let connector = connection
        .tls
        .then(|| tls::connector(connection.insecure_tls))
        .transpose()?;
    let (socket, _) = timeout(
        CONNECT_TIMEOUT,
        connect_async_tls_with_config(url, limits, false, connector),
    )
    .await??;
    Ok(socket)
}
