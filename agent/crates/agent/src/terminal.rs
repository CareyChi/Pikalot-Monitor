use std::{
    io::{self, Read, Write},
    num::NonZeroU16,
    thread::{self, JoinHandle},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use pikalot_protocol::{envelope::Payload, OpenStream, StreamErrorCode};
use serde::Deserialize;
use tokio::{
    sync::{mpsc, watch},
    task::{spawn_blocking, JoinSet},
    time::{interval, MissedTickBehavior},
};
use tokio_tungstenite::tungstenite::{Bytes, Message};

use crate::{
    data_stream::{self, Socket},
    downlink::{disabled_result, invalid_result},
    AgentError, Config, Session,
};

#[cfg(target_os = "linux")]
#[path = "terminal/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "terminal/windows.rs"]
mod platform;

pub(crate) use platform::supports_terminal;
#[cfg(target_os = "linux")]
pub(crate) use platform::ShutdownSignals;

#[derive(Clone, Copy)]
struct Size {
    cols: NonZeroU16,
    rows: NonZeroU16,
}

impl Size {
    fn new(cols: u32, rows: u32) -> Option<Self> {
        if cols > platform::MAX_DIMENSION || rows > platform::MAX_DIMENSION {
            return None;
        }
        Some(Self {
            cols: NonZeroU16::new(cols as u16)?,
            rows: NonZeroU16::new(rows as u16)?,
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Request {
    Resize { cols: u32, rows: u32 },
}

enum Input {
    Bytes(Bytes),
    Resize(Size),
}

pub(crate) async fn dispatch(
    request: OpenStream,
    session: &Session,
    config: &Config,
    tasks: &mut JoinSet<()>,
    mut stop: watch::Receiver<bool>,
) -> Result<(), AgentError> {
    let payload = Payload::OpenStream(request.clone());
    let failure = if let Some(disabled) = disabled_result(&payload, &session.node_config()) {
        Some(disabled)
    } else if !supports_terminal() {
        Some(data_stream::error(
            request.token.clone(),
            StreamErrorCode::StreamErrorUnsupported,
            "节点不具备终端能力".into(),
        ))
    } else {
        invalid_result(&payload)
    };
    if let Some(failure) = failure {
        session.send(failure).await?;
        return Ok(());
    }

    let Some(size) = request
        .cols
        .zip(request.rows)
        .and_then(|(cols, rows)| Size::new(cols, rows))
    else {
        session
            .send(data_stream::error(
                request.token,
                StreamErrorCode::StreamErrorFailed,
                "终端窗口尺寸超出范围".into(),
            ))
            .await?;
        return Ok(());
    };
    if *stop.borrow() {
        session
            .send(data_stream::error(
                request.token,
                StreamErrorCode::StreamErrorFailed,
                "节点正在卸载".into(),
            ))
            .await?;
        return Ok(());
    }
    let session = session.clone();
    let connection = data_stream::Connection::new(config);
    tasks.spawn(async move {
        let prepared = spawn_blocking(move || Terminal::start(size))
            .await
            .map_err(AgentError::from)
            .and_then(|terminal| terminal);
        let mut terminal = match prepared {
            Ok(terminal) => terminal,
            Err(error) => {
                report_failed(&session, request.token, &error, &mut stop).await;
                return;
            }
        };
        let result = tokio::select! {
            biased;
            _ = stop.wait_for(|stopping| *stopping) => Ok(()),
            result = data_stream::spawn(connection, &request.token, async |socket| terminal.serve(socket).await) => result,
        };
        terminal.finish().await;
        if let Err(error) = result {
            report_failed(&session, request.token, &error, &mut stop).await;
        }
    });
    Ok(())
}

async fn report_failed(
    session: &Session,
    token: String,
    error: &AgentError,
    stop: &mut watch::Receiver<bool>,
) {
    tokio::select! {
        biased;
        _ = stop.wait_for(|stopping| *stopping) => {}
        _ = data_stream::report_failed(session, token, error) => {}
    }
}

struct Terminal {
    process: Option<platform::Process>,
    input: Option<mpsc::Sender<Input>>,
    output: Option<mpsc::Receiver<io::Result<Vec<u8>>>>,
    workers: Vec<JoinHandle<io::Result<()>>>,
}

impl Terminal {
    fn start(size: Size) -> Result<Self, AgentError> {
        let (process, input, output, resizer) = platform::start(size)?;
        let (in_tx, in_rx) = mpsc::channel(1);
        let (out_tx, out_rx) = mpsc::channel(8);
        let mut terminal = Self {
            process: Some(process),
            input: Some(in_tx),
            output: Some(out_rx),
            workers: Vec::new(),
        };
        let workers = (|| -> io::Result<()> {
            terminal.workers.push(
                thread::Builder::new()
                    .name("terminal-output".into())
                    .spawn(move || read_output(output, out_tx))?,
            );
            terminal.workers.push(
                thread::Builder::new()
                    .name("terminal-input".into())
                    .spawn(move || write_input(input, resizer, in_rx))?,
            );
            Ok(())
        })();
        if let Err(error) = workers {
            if let Some(cleanup) = terminal.take_cleanup() {
                cleanup();
            }
            return Err(error.into());
        }
        Ok(terminal)
    }

    async fn serve(&mut self, socket: Socket) -> Result<(), AgentError> {
        let (mut sink, mut stream) = socket.split();
        let (pong, mut ping) = mpsc::channel(1);
        let input = self.input.as_ref().expect("终端输入已启动");
        let output = self.output.as_mut().expect("终端输出已启动");
        let process = self.process.as_ref().expect("终端进程已启动");
        let mut check = interval(Duration::from_millis(50));
        check.set_missed_tick_behavior(MissedTickBehavior::Skip);
        tokio::select! {
            biased;
            result = async {
                loop {
                    tokio::select! {
                        bytes = output.recv() => match bytes {
                            Some(bytes) => sink.send(Message::Binary(bytes?.into())).await?,
                            None => break,
                        },
                        Some(()) = ping.recv() => sink.flush().await?,
                    }
                }
                sink.close().await?;
                Ok(())
            } => result,
            result = async {
                while let Some(frame) = stream.next().await {
                    let command = match frame? {
                        Message::Binary(bytes) => Input::Bytes(bytes),
                        Message::Text(text) => {
                            let Request::Resize { cols, rows } = serde_json::from_str(&text)?;
                            Input::Resize(Size::new(cols, rows).ok_or("终端窗口尺寸无效")?)
                        }
                        Message::Ping(_) => {
                            let _ = pong.try_send(());
                            continue;
                        }
                        Message::Pong(_) => continue,
                        Message::Close(_) => break,
                        Message::Frame(_) => unreachable!("WebSocket 不交付原始帧"),
                    };
                    input.send(command).await?;
                }
                Ok(())
            } => result,
            _ = input.closed() => Err("终端输入已关闭".into()),
            result = async {
                loop {
                    check.tick().await;
                    if process.exited()? {
                        break Ok(());
                    }
                }
            } => result,
        }
    }

    fn take_cleanup(&mut self) -> Option<impl FnOnce() + Send + 'static> {
        let process = self.process.take()?;
        self.input.take();
        self.output.take();
        let workers = std::mem::take(&mut self.workers);
        Some(move || {
            if let Err(error) = process.stop() {
                tracing::warn!(%error, "回收终端进程失败");
            }
            for worker in workers {
                match worker.join() {
                    Ok(Err(error)) if !platform::output_closed(&error) => {
                        tracing::debug!(%error, "终端 I/O 异常结束");
                    }
                    Err(error) => tracing::error!(?error, "终端 I/O 线程异常退出"),
                    Ok(_) => {}
                }
            }
        })
    }

    async fn finish(mut self) {
        if let Some(cleanup) = self.take_cleanup() {
            let _ = spawn_blocking(cleanup).await;
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Some(cleanup) = self.take_cleanup() {
            thread::spawn(cleanup);
        }
    }
}

fn read_output(mut file: impl Read, output: mpsc::Sender<io::Result<Vec<u8>>>) -> io::Result<()> {
    let mut buffer = [0; 8192];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => {
                // 关闭会话后继续排空管道，旧版 ConPTY 关闭时需要读端仍在工作。
                let _ = output.blocking_send(Ok(buffer[..count].to_vec()));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) if platform::output_closed(&error) => return Ok(()),
            Err(error) => {
                let _ = output.blocking_send(Err(error));
                return Ok(());
            }
        }
    }
}

fn write_input(
    mut file: impl Write,
    resizer: platform::Resizer,
    mut input: mpsc::Receiver<Input>,
) -> io::Result<()> {
    while let Some(command) = input.blocking_recv() {
        match command {
            Input::Bytes(bytes) => file.write_all(&bytes)?,
            Input::Resize(size) => resizer.resize(size)?,
        }
    }
    Ok(())
}
