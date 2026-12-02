use std::{future::Future, io, time::Duration};

use futures_util::{SinkExt, StreamExt};
use pikalot_protocol::OpenStream;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::mpsc,
    task::JoinSet,
    time::timeout,
};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};

use crate::{
    data_stream::{self, Connection, Socket},
    AgentError, Config, Session,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MESSAGE_LIMIT: usize = 1024 * 1024;
const CHUNK: usize = 64 * 1024;

pub(crate) fn spawn(
    tasks: &mut JoinSet<()>,
    session: Session,
    config: &Config,
    request: OpenStream,
) {
    let connection = Connection::new(config);
    let address = request.local_address.expect("内网穿透目标已校验");
    tasks.spawn(async move {
        let connected = async {
            let local = connect_local(TcpStream::connect(address), CONNECT_TIMEOUT).await?;
            let limits = WebSocketConfig::default()
                .max_frame_size(Some(MESSAGE_LIMIT))
                .max_message_size(Some(MESSAGE_LIMIT));
            let socket = data_stream::connect(connection, &request.token, Some(limits)).await?;
            Ok::<_, AgentError>((local, socket))
        }
        .await;
        match connected {
            Ok((local, socket)) => {
                if relay(local, socket).await.is_err() {
                    tracing::debug!("内网穿透数据连接异常结束");
                }
            }
            Err(error) => data_stream::report_failed(&session, request.token, &error).await,
        }
    });
}

async fn connect_local(
    connecting: impl Future<Output = io::Result<TcpStream>>,
    deadline: Duration,
) -> Result<TcpStream, AgentError> {
    Ok(timeout(deadline, connecting).await??)
}

async fn relay(local: TcpStream, socket: Socket) -> Result<(), AgentError> {
    let (mut input, mut output) = local.into_split();
    let (mut sink, mut stream) = socket.split();
    let (pong, mut flush) = mpsc::channel(1);
    tokio::select! {
        result = async {
            let mut buffer = vec![0; CHUNK];
            loop {
                tokio::select! {
                    count = input.read(&mut buffer) => {
                        let count = count?;
                        if count == 0 {
                            return Ok(());
                        }
                        sink.send(Message::Binary(buffer[..count].to_vec().into())).await?;
                    }
                    Some(()) = flush.recv() => sink.flush().await?,
                }
            }
        } => result,
        result = async {
            while let Some(message) = stream.next().await {
                match message? {
                    Message::Binary(bytes) => output.write_all(&bytes).await?,
                    Message::Ping(_) => { let _ = pong.try_send(()); }
                    Message::Pong(_) => {}
                    Message::Close(_) => break,
                    Message::Text(_) => return Err("内网穿透需要二进制帧".into()),
                    Message::Frame(_) => unreachable!("WebSocket 不交付原始帧"),
                }
            }
            Ok(())
        } => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future;
    use tokio::time::advance;

    #[tokio::test(start_paused = true)]
    async fn local_connection_has_one_ten_second_deadline() {
        let connecting = connect_local(future::pending(), CONNECT_TIMEOUT);
        tokio::pin!(connecting);
        assert!(futures_util::poll!(&mut connecting).is_pending());
        advance(Duration::from_secs(9)).await;
        assert!(futures_util::poll!(&mut connecting).is_pending());
        advance(Duration::from_secs(1)).await;
        assert_eq!(
            connecting.await.unwrap_err().to_string(),
            "deadline has elapsed"
        );
    }
}
