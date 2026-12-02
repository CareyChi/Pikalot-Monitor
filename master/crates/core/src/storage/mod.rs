mod cleanup;
mod init;
pub mod migrations;

pub use init::{initialize, valid_agent_address, InitOptions};
pub use rusqlite::Transaction;

use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::{
    error::Error,
    fs,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};
use tokio::sync::{mpsc, oneshot};

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;

pub const MAIN_DB_FILENAME: &str = "pikalot.db";

pub fn open_read_only(path: &Path) -> Result<Connection> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    Ok(connection)
}

pub fn open_writable(path: &Path) -> Result<Connection> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let mut directory = fs::DirBuilder::new();
        directory.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            directory.mode(0o700);
        }
        directory.create(parent)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // SQLite 的 WAL 与共享内存文件沿用主库权限。
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .open(path)?;
    }
    let connection = Connection::open(path)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    let mode: String = connection.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if mode != "wal" {
        return Err(format!("无法启用 WAL: {mode}").into());
    }
    Ok(connection)
}

type WriteJob = Box<dyn FnOnce(&mut Connection) + Send>;

pub struct Database {
    path: PathBuf,
    writes: mpsc::Sender<WriteJob>,
    writer: JoinHandle<()>,
    waf: crate::waf::AccessGuard,
}

impl Database {
    pub fn data_dir(&self) -> &Path {
        self.path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }

    /// 在服务装配时为主库创建一个写线程，业务模块共享此实例。
    pub fn open(path: PathBuf) -> Result<Self> {
        let mut connection = open_writable(&path)?;
        let waf = crate::waf::AccessGuard::load(&connection)?;
        let (writes, mut queue) = mpsc::channel::<WriteJob>(64);
        let writer = thread::Builder::new()
            .name("pikalot-db-writer".into())
            .spawn(move || {
                while let Some(job) = queue.blocking_recv() {
                    job(&mut connection);
                }
            })?;
        Ok(Self {
            path,
            writes,
            writer,
            waf,
        })
    }

    pub async fn read<T, F>(&self, query: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
    {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || query(&open_read_only(&path)?)).await?
    }

    pub async fn migrate(&self, groups: Vec<migrations::MigrationGroup>) -> Result<()> {
        let waf = self.waf.clone();
        self.call_writer(move |connection| {
            migrations::apply(connection, &groups)?;
            waf.reload_manual(connection)
        })
        .await
    }

    pub fn waf(&self) -> &crate::waf::AccessGuard {
        &self.waf
    }

    /// 将一批相关写入放在同一事务内，出错时整体回滚。
    pub async fn write<T, F>(&self, batch: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> Result<T> + Send + 'static,
    {
        self.write_with_completion(move |transaction| (batch(transaction), |_| {}))
            .await
    }

    /// 在写线程上执行事务，并在事务结束后、回复调用方前通知提交结果。
    /// 回调由事务闭包返回，即使调用方不再等待，已入队的任务仍会执行回调。
    pub async fn write_with_completion<T, F, C>(&self, batch: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> (Result<T>, C) + Send + 'static,
        C: FnOnce(bool),
    {
        self.call_writer(move |connection| {
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (written, complete) = batch(&transaction);
            let result = match written {
                Ok(value) => transaction.commit().map(|()| value).map_err(Into::into),
                Err(error) => {
                    drop(transaction);
                    Err(error)
                }
            };
            complete(result.is_ok());
            result
        })
        .await
    }

    async fn call_writer<T, F>(&self, action: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    {
        let (reply, result) = oneshot::channel();
        self.writes
            .send(Box::new(move |connection| {
                // 调用方取消等待时，已经入队的事务仍须完成。
                let _ = reply.send(action(connection));
            }))
            .await
            .map_err(|_| "数据库写线程已退出")?;
        result.await?
    }

    /// 停止接收写入，并等待已入队的事务提交或回滚。
    pub async fn close(self) -> Result<()> {
        drop(self.writes);
        tokio::task::spawn_blocking(move || self.writer.join().is_ok())
            .await?
            .then_some(())
            .ok_or_else(|| "数据库写线程异常退出".into())
    }
}

#[cfg(test)]
mod p5_tests;
#[cfg(test)]
mod tests;
