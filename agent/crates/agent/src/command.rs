use std::{
    fs::File,
    io::{self, Read},
    process::ExitStatus,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use pikalot_protocol::{envelope::Payload, RunTask, TaskErrorCode, TaskResult};
use tokio::{
    sync::watch,
    task::{spawn_blocking, JoinSet},
    time::{sleep, timeout, Instant},
};

use crate::Session;

#[cfg(target_os = "linux")]
#[path = "command/linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "command/windows.rs"]
mod platform;

const OUTPUT_LIMIT: usize = 1024 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);

pub(crate) fn failed(run_id: u64, error: String) -> TaskResult {
    TaskResult {
        run_id,
        error_code: Some(TaskErrorCode::TaskErrorFailed as i32),
        error: Some(error),
        ..Default::default()
    }
}

pub(crate) fn spawn(
    tasks: &mut JoinSet<()>,
    session: Session,
    request: RunTask,
    mut stop: watch::Receiver<bool>,
) {
    tasks.spawn(async move {
        let result = execute(request, stop.clone(), COMMAND_TIMEOUT, platform::start).await;
        if !*stop.borrow() {
            tokio::select! {
                _ = stop.changed() => {}
                _ = session.send(Payload::TaskResult(result)) => {}
            }
        }
    });
}

async fn execute(
    request: RunTask,
    mut stop: watch::Receiver<bool>,
    deadline: Duration,
    start: impl FnOnce(&str) -> io::Result<(platform::Process, File, File)>,
) -> TaskResult {
    let started = Instant::now();
    if *stop.borrow() {
        return failed(request.run_id, "节点正在退出".into());
    }
    let mut running = match Running::start(&request.command, start) {
        Ok(running) => running,
        Err(error) => {
            let mut result = failed(request.run_id, error.to_string());
            result.duration_ms = started.elapsed().as_millis() as u64;
            return result;
        }
    };
    let outcome = timeout(deadline, running.wait(&mut stop)).await;
    let finished = running.finish().await;
    let mut result = match outcome {
        Ok(Ok(())) => match finished {
            Ok(status) => match status.code() {
                Some(code) => TaskResult {
                    run_id: request.run_id,
                    success: status.success(),
                    exit_code: Some(code),
                    ..Default::default()
                },
                None => failed(request.run_id, status.to_string()),
            },
            Err(error) => failed(request.run_id, error.to_string()),
        },
        Ok(Err(error)) => failed(request.run_id, error.to_string()),
        Err(error) => TaskResult {
            run_id: request.run_id,
            error_code: Some(TaskErrorCode::TaskErrorTimeout as i32),
            error: Some(error.to_string()),
            ..Default::default()
        },
    };
    (result.output, result.truncated) = running
        .capture
        .lock()
        .expect("命令输出锁未中毒")
        .take(result.success);
    result.duration_ms = started.elapsed().as_millis() as u64;
    result
}

#[derive(Default)]
struct Capture {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    stdout_truncated: bool,
    stderr_truncated: bool,
}

impl Capture {
    fn append(&mut self, bytes: &[u8], stderr: bool) {
        if stderr {
            let remaining = OUTPUT_LIMIT - self.stdout.len() - self.stderr.len();
            let count = remaining.min(bytes.len());
            self.stderr.extend_from_slice(&bytes[..count]);
            self.stderr_truncated |= count < bytes.len();
        } else {
            let count = (OUTPUT_LIMIT - self.stdout.len()).min(bytes.len());
            self.stdout.extend_from_slice(&bytes[..count]);
            self.stdout_truncated |= count < bytes.len();
            let remaining = OUTPUT_LIMIT - self.stdout.len();
            self.stderr_truncated |= self.stderr.len() > remaining;
            self.stderr.truncate(remaining);
        }
    }

    fn take(&mut self, success: bool) -> (Vec<u8>, bool) {
        let mut output = std::mem::take(&mut self.stdout);
        if !success {
            output.append(&mut self.stderr);
        }
        (
            output,
            self.stdout_truncated || (!success && self.stderr_truncated),
        )
    }
}

struct Running {
    process: Option<platform::Process>,
    workers: Vec<thread::JoinHandle<io::Result<()>>>,
    capture: Arc<Mutex<Capture>>,
    output_stop: Arc<AtomicBool>,
}

impl Running {
    fn start(
        command: &str,
        start: impl FnOnce(&str) -> io::Result<(platform::Process, File, File)>,
    ) -> io::Result<Self> {
        let (process, stdout, stderr) = start(command)?;
        let mut running = Self {
            process: Some(process),
            workers: Vec::new(),
            capture: Arc::default(),
            output_stop: Arc::default(),
        };
        for (file, stderr) in [(stdout, false), (stderr, true)] {
            let capture = Arc::clone(&running.capture);
            let stop = Arc::clone(&running.output_stop);
            running.workers.push(
                thread::Builder::new()
                    .name("command-output".into())
                    .spawn(move || read_output(file, stderr, capture, stop))?,
            );
        }
        Ok(running)
    }

    async fn wait(&self, stop: &mut watch::Receiver<bool>) -> io::Result<()> {
        let process = self.process.as_ref().expect("命令进程已启动");
        loop {
            if *stop.borrow() {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "节点正在退出"));
            }
            if process.exited()? {
                return Ok(());
            }
            tokio::select! {
                result = stop.changed() => {
                    if result.is_err() {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "节点已停止"));
                    }
                }
                _ = sleep(Duration::from_millis(10)) => {}
            }
        }
    }

    fn take_cleanup(&mut self) -> Option<impl FnOnce() -> io::Result<ExitStatus> + Send + 'static> {
        let process = self.process.take()?;
        let workers = std::mem::take(&mut self.workers);
        let stop = Arc::clone(&self.output_stop);
        Some(move || {
            let status = process.finish();
            stop.store(true, Ordering::Release);
            let mut output = Ok(());
            for worker in workers {
                let result = worker
                    .join()
                    .unwrap_or_else(|_| Err(io::Error::other("命令输出线程异常退出")));
                if output.is_ok() {
                    output = result;
                }
            }
            status.and_then(|status| output.map(|()| status))
        })
    }

    async fn finish(&mut self) -> io::Result<ExitStatus> {
        let cleanup = self.take_cleanup().expect("命令进程只回收一次");
        spawn_blocking(cleanup).await.map_err(io::Error::other)?
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(cleanup) = self.take_cleanup() {
            thread::spawn(cleanup);
        }
    }
}

fn read_output(
    mut file: File,
    stderr: bool,
    capture: Arc<Mutex<Capture>>,
    stop: Arc<AtomicBool>,
) -> io::Result<()> {
    let mut buffer = [0; 8192];
    let mut remaining = OUTPUT_LIMIT;
    loop {
        let stopping = stop.load(Ordering::Acquire);
        if stopping && remaining == 0 {
            return Ok(());
        }
        match file.read(&mut buffer) {
            Ok(0) => return Ok(()),
            Ok(count) => {
                capture
                    .lock()
                    .expect("命令输出锁未中毒")
                    .append(&buffer[..count], stderr);
                if stopping {
                    remaining = remaining.saturating_sub(count);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if stopping {
                    return Ok(());
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(()),
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
#[path = "command/tests.rs"]
mod tests;
