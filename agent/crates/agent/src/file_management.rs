use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::{
    fs::{self, File},
    io::{AsyncReadExt, AsyncWriteExt},
};
use tokio_tungstenite::tungstenite::Message;

use crate::{data_stream::Socket, AgentError};

const CHUNK: usize = 1024 * 1024;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    List { path: String },
    Download { path: String },
    Upload { path: String, size: u64 },
    Delete { path: String },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Reply<'a> {
    List { path: &'a str, entries: Vec<Entry> },
    DownloadBegin { size: u64 },
    Done,
    Error { detail: &'a str },
}

#[derive(Serialize)]
struct Entry {
    name: String,
    #[serde(rename = "type")]
    kind: EntryKind,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum EntryKind {
    Dir,
    File,
}

enum Upload {
    Idle,
    Receiving { file: File, remaining: u64 },
    Discarding,
}

pub(crate) async fn serve(mut socket: Socket) -> Result<(), AgentError> {
    let mut upload = Upload::Idle;
    while let Some(message) = socket.next().await {
        match message? {
            Message::Text(text) => {
                if matches!(upload, Upload::Receiving { .. }) {
                    upload = Upload::Discarding;
                    send_error(&mut socket, "上传期间收到文本帧").await?;
                    continue;
                }
                upload = Upload::Idle;
                match serde_json::from_str(text.as_str()) {
                    Ok(Request::List { path }) => match list(&path).await {
                        Ok(entries) => {
                            send_reply(
                                &mut socket,
                                Reply::List {
                                    path: &path,
                                    entries,
                                },
                            )
                            .await?
                        }
                        Err(error) => send_error(&mut socket, &error.to_string()).await?,
                    },
                    Ok(Request::Delete { path }) => match delete(&path).await {
                        Ok(()) => send_reply(&mut socket, Reply::Done).await?,
                        Err(error) => send_error(&mut socket, &error.to_string()).await?,
                    },
                    Ok(Request::Download { path }) => download(&mut socket, &path).await?,
                    Ok(Request::Upload { path, size }) => {
                        upload = match File::create(path).await {
                            Ok(_) if size == 0 => {
                                send_reply(&mut socket, Reply::Done).await?;
                                Upload::Idle
                            }
                            Ok(file) => Upload::Receiving {
                                file,
                                remaining: size,
                            },
                            Err(error) => {
                                send_error(&mut socket, &error.to_string()).await?;
                                Upload::Discarding
                            }
                        };
                    }
                    Err(_) => {
                        upload = Upload::Discarding;
                        send_error(&mut socket, "文件操作请求无效").await?;
                    }
                }
            }
            Message::Binary(bytes) => {
                upload = receive_chunk(&mut socket, upload, &bytes).await?;
            }
            Message::Ping(_) => socket.flush().await?,
            Message::Close(_) => {
                socket.flush().await?;
                break;
            }
            _ => {}
        }
    }
    Ok(())
}

async fn receive_chunk(
    socket: &mut Socket,
    upload: Upload,
    bytes: &[u8],
) -> Result<Upload, AgentError> {
    let failure = match upload {
        Upload::Discarding => return Ok(Upload::Discarding),
        Upload::Idle => "没有进行中的上传".into(),
        Upload::Receiving {
            mut file,
            remaining,
        } => {
            if bytes.len() > CHUNK {
                "上传分块超过 1 MiB".into()
            } else if bytes.len() as u64 > remaining {
                "上传数据超过声明大小".into()
            } else {
                let remaining = remaining - bytes.len() as u64;
                match write_chunk(&mut file, bytes).await {
                    Ok(()) if remaining == 0 => {
                        send_reply(socket, Reply::Done).await?;
                        return Ok(Upload::Idle);
                    }
                    Ok(()) => return Ok(Upload::Receiving { file, remaining }),
                    Err(error) => error.to_string(),
                }
            }
        }
    };
    send_error(socket, &failure).await?;
    Ok(Upload::Discarding)
}

async fn write_chunk(file: &mut File, bytes: &[u8]) -> std::io::Result<()> {
    file.write_all(bytes).await?;
    file.flush().await
}

async fn list(path: &str) -> std::io::Result<Vec<Entry>> {
    let mut entries = fs::read_dir(path).await?;
    let mut reply = Vec::new();
    while let Some(entry) = entries.next_entry().await? {
        let file_type = entry.file_type().await?;
        let is_dir = if file_type.is_symlink() {
            fs::metadata(entry.path())
                .await
                .is_ok_and(|target| target.is_dir())
        } else {
            file_type.is_dir()
        };
        reply.push(Entry {
            name: entry.file_name().to_string_lossy().into_owned(),
            kind: if is_dir {
                EntryKind::Dir
            } else {
                EntryKind::File
            },
        });
    }
    Ok(reply)
}

async fn delete(path: &str) -> std::io::Result<()> {
    let file_type = fs::symlink_metadata(path).await?.file_type();
    #[cfg(windows)]
    let is_dir = {
        use std::os::windows::fs::FileTypeExt;
        file_type.is_dir() || file_type.is_symlink_dir()
    };
    #[cfg(not(windows))]
    let is_dir = file_type.is_dir();
    if is_dir {
        fs::remove_dir(path).await
    } else {
        fs::remove_file(path).await
    }
}

async fn download(socket: &mut Socket, path: &str) -> Result<(), AgentError> {
    let (mut file, mut remaining) = match open_download(path).await {
        Ok(opened) => opened,
        Err(error) => return send_error(socket, &error.to_string()).await,
    };
    send_reply(socket, Reply::DownloadBegin { size: remaining }).await?;
    let mut chunk = vec![0; remaining.min(CHUNK as u64) as usize];
    while remaining > 0 {
        let size = remaining.min(CHUNK as u64) as usize;
        if let Err(error) = file.read_exact(&mut chunk[..size]).await {
            return send_error(socket, &error.to_string()).await;
        }
        socket
            .send(Message::Binary(chunk[..size].to_vec().into()))
            .await?;
        remaining -= size as u64;
    }
    send_reply(socket, Reply::Done).await
}

async fn open_download(path: &str) -> std::io::Result<(File, u64)> {
    let file = File::open(path).await?;
    let metadata = file.metadata().await?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "路径不是文件",
        ));
    }
    Ok((file, metadata.len()))
}

async fn send_reply(socket: &mut Socket, reply: Reply<'_>) -> Result<(), AgentError> {
    let text = serde_json::to_string(&reply)?;
    socket.send(Message::Text(text.into())).await?;
    Ok(())
}

async fn send_error(socket: &mut Socket, detail: &str) -> Result<(), AgentError> {
    send_reply(socket, Reply::Error { detail }).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::{net::TcpListener, time::timeout};
    use tokio_tungstenite::{accept_async, connect_async};

    #[tokio::test]
    async fn write_failure_discards_chunks_and_allows_the_next_request() {
        timeout(Duration::from_secs(5), async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("fixture");
            fs::write(&path, b"unchanged").await.unwrap();
            let file = File::open(&path).await.unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            let master = tokio::spawn(async move {
                let mut peer = accept_async(listener.accept().await.unwrap().0)
                    .await
                    .unwrap();
                peer.send(Message::Binary(vec![1].into())).await.unwrap();
                let Message::Text(error) = peer.next().await.unwrap().unwrap() else {
                    panic!("预期文件协议错误帧");
                };
                assert!(error.starts_with(r#"{"type":"error","detail":"#));
                peer.send(Message::Binary(vec![2].into())).await.unwrap();
                let request = serde_json::json!({
                    "op": "upload",
                    "size": 0,
                    "path": path.to_str().unwrap(),
                })
                .to_string();
                peer.send(Message::Text(request.into())).await.unwrap();
                assert_eq!(
                    peer.next().await.unwrap().unwrap(),
                    Message::Text(r#"{"type":"done"}"#.into())
                );
                assert_eq!(fs::metadata(path).await.unwrap().len(), 0);
                peer.close(None).await.unwrap();
            });
            let (mut socket, _) = connect_async(url).await.unwrap();
            let mut upload = Upload::Receiving { file, remaining: 2 };
            for _ in 0..2 {
                let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
                    panic!("预期上传二进制帧");
                };
                upload = receive_chunk(&mut socket, upload, &bytes).await.unwrap();
                assert!(matches!(upload, Upload::Discarding));
            }
            serve(socket).await.unwrap();
            master.await.unwrap();
        })
        .await
        .unwrap();
    }
}
