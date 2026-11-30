use axum::{extract::ConnectInfo, Extension, Router};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use pikalot_core::storage::Result;
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::{btree_map::Entry, BTreeMap},
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{oneshot, watch},
    task::{JoinHandle, JoinSet},
    time::{sleep_until, Instant},
};
use tokio_util::{
    sync::CancellationToken,
    task::{task_tracker::TaskTrackerToken, TaskTracker},
};

const SHUTDOWN_RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_PORT_RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

fn listen_addr(port: u16) -> SocketAddr {
    #[cfg(any(test, feature = "loopback-listen"))]
    {
        SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port))
    }
    #[cfg(not(any(test, feature = "loopback-listen")))]
    {
        SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, port))
    }
}

#[derive(Clone)]
pub struct PortClosing(pub CancellationToken);

#[derive(Clone, Copy)]
pub struct LocalPort(pub u16);

struct CloseCommand {
    closed_tx: oneshot::Sender<()>,
    tracking: TaskTrackerToken,
}

struct PortEntry {
    drain: CancellationToken,
    close_tx: oneshot::Sender<CloseCommand>,
    task: JoinHandle<io::Result<()>>,
}

struct ListenersInner {
    router: Mutex<Option<Router>>,
    ports: Mutex<BTreeMap<u16, PortEntry>>,
    fatal_tx: watch::Sender<Option<String>>,
    draining_tasks: TaskTracker,
    shutdown_response_timeout: Duration,
    close_port_response_timeout: Duration,
    shutdown_force: CancellationToken,
}

#[derive(Clone)]
pub struct Listeners {
    inner: Arc<ListenersInner>,
}

impl Default for Listeners {
    fn default() -> Self {
        Self::new()
    }
}

impl Listeners {
    pub fn new() -> Self {
        let (fatal_tx, _) = watch::channel(None);
        Self {
            inner: Arc::new(ListenersInner {
                router: Mutex::new(None),
                ports: Mutex::new(BTreeMap::new()),
                fatal_tx,
                draining_tasks: TaskTracker::new(),
                shutdown_response_timeout: SHUTDOWN_RESPONSE_TIMEOUT,
                close_port_response_timeout: CLOSE_PORT_RESPONSE_TIMEOUT,
                shutdown_force: CancellationToken::new(),
            }),
        }
    }

    pub fn set_router(&self, router: Router) {
        let mut guard = self.inner.router.lock().unwrap();
        assert!(guard.is_none(), "监听路由已设置");
        *guard = Some(router);
    }

    pub fn is_open(&self, port: u16) -> bool {
        self.inner.ports.lock().unwrap().contains_key(&port)
    }

    /// 使用已注册的路由模板监听指定端口。
    pub fn open_port(&self, port: u16) -> io::Result<()> {
        let router = self
            .inner
            .router
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| io::Error::other("监听路由尚未初始化"))?;
        self.open(port, router)
    }

    pub fn open(&self, port: u16, router: Router) -> io::Result<()> {
        let mut guard = self.inner.ports.lock().unwrap();
        let Entry::Vacant(entry) = guard.entry(port) else {
            return Err(io::Error::new(io::ErrorKind::AddrInUse, "面板端口已在监听"));
        };
        let addr = listen_addr(port);
        let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
        #[cfg(unix)]
        socket.set_reuse_address(true)?;
        if addr.is_ipv6() {
            socket.set_only_v6(false)?;
        }
        socket.set_nonblocking(true)?;
        socket.bind(&addr.into())?;
        socket.listen(1024)?;
        let listener = TcpListener::from_std(socket.into())?;
        let drain = CancellationToken::new();
        let port_closing = CancellationToken::new();
        let (close_tx, close_rx) = oneshot::channel();
        let router = router
            .layer(Extension(PortClosing(port_closing.clone())))
            .layer(Extension(LocalPort(port)));
        let inner = Arc::clone(&self.inner);
        entry.insert(PortEntry {
            task: tokio::spawn(accept(
                inner,
                listener,
                router,
                drain.clone(),
                port_closing,
                close_rx,
            )),
            drain,
            close_tx,
        });
        Ok(())
    }

    /// 停止监听，通知端口上的连接关闭，HTTP 响应由后台任务收尾。
    pub async fn close_port(&self, port: u16) -> Result<()> {
        let (closed_tx, closed_rx) = oneshot::channel();
        let task = {
            let mut ports = self.inner.ports.lock().unwrap();
            let Some(entry) = ports.remove(&port) else {
                return Ok(());
            };
            // 移除监听登记时同时登记收尾任务，避免停机漏等。
            let _ = entry.close_tx.send(CloseCommand {
                closed_tx,
                tracking: self.inner.draining_tasks.token(),
            });
            entry.task
        };
        // 等监听套接字释放，调用方可能正在此端口上处理请求。
        if closed_rx.await.is_err() {
            task.await??;
        }
        Ok(())
    }

    pub async fn wait_fatal_error(&self) -> Result<()> {
        let mut rx = self.inner.fatal_tx.subscribe();
        loop {
            if let Some(error) = rx.borrow().clone() {
                return Err(io::Error::other(error).into());
            }
            if rx.changed().await.is_err() {
                return Ok(());
            }
        }
    }

    pub async fn shutdown(&self) -> Result<()> {
        let entries: Vec<PortEntry> = {
            let mut guard = self.inner.ports.lock().unwrap();
            self.inner.shutdown_force.cancel();
            self.inner.draining_tasks.close();
            let ports: Vec<u16> = guard.keys().copied().collect();
            let mut list = Vec::with_capacity(ports.len());
            for port in ports {
                if let Some(entry) = guard.remove(&port) {
                    entry.drain.cancel();
                    list.push(entry);
                }
            }
            list
        };
        let mut result = Ok(());
        for entry in entries {
            let join = entry.task.await;
            let step = join
                .map_err(Into::into)
                .and_then(|res| res.map_err(Into::into));
            result = result.and(step);
        }
        self.inner.draining_tasks.wait().await;
        *self.inner.router.lock().unwrap() = None;
        result
    }
}

async fn accept(
    inner: Arc<ListenersInner>,
    listener: TcpListener,
    router: Router,
    drain: CancellationToken,
    port_closing: CancellationToken,
    mut close_rx: oneshot::Receiver<CloseCommand>,
) -> io::Result<()> {
    let mut connections = JoinSet::new();
    let graceful = CancellationToken::new();

    let close_cmd = loop {
        tokio::select! {
            biased;
            cmd = &mut close_rx => break cmd.ok(),
            () = drain.cancelled() => break None,
            Some(_) = connections.join_next() => {}
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(connection) => connection,
                    Err(error) => {
                        port_closing.cancel();
                        let _ = inner.fatal_tx.send(Some(error.to_string()));
                        return Err(error);
                    }
                };
                let service = router.clone().layer(Extension(ConnectInfo(peer)));
                connections.spawn(serve_connection(stream, service, graceful.clone()));
            }
        }
    };

    // 先释放监听套接字，再通知该端口上的连接关闭。
    drop(listener);
    port_closing.cancel();
    let closing_port = close_cmd.is_some();
    let response_timeout = if closing_port {
        inner.close_port_response_timeout
    } else {
        inner.shutdown_response_timeout
    };
    let deadline = Instant::now() + response_timeout;
    graceful.cancel();
    let _tracking = close_cmd.map(|cmd| {
        let _ = cmd.closed_tx.send(());
        cmd.tracking
    });

    tokio::select! {
        biased;
        () = inner.shutdown_force.cancelled(), if closing_port => {}
        () = sleep_until(deadline) => {}
        () = drain_connections(&mut connections) => return Ok(()),
    }
    connections.abort_all();
    drain_connections(&mut connections).await;
    Ok(())
}

async fn drain_connections(connections: &mut JoinSet<()>) {
    while connections.join_next().await.is_some() {}
}

async fn serve_connection(stream: TcpStream, router: Router, graceful: CancellationToken) {
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(Duration::from_secs(10))
        .serve_connection(TokioIo::new(stream), TowerToHyperService::new(router))
        .with_upgrades();
    tokio::pin!(connection);
    let result = tokio::select! {
        biased;
        () = graceful.cancelled() => {
            connection.as_mut().graceful_shutdown();
            connection.await
        }
        result = &mut connection => result,
    };
    if result.is_err() {
        tracing::debug!("HTTP 连接未正常结束");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener as StdTcpListener};
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        time::timeout,
    };

    #[test]
    fn test_mode_uses_ipv4_loopback() {
        assert_eq!(
            listen_addr(8080),
            SocketAddr::from((Ipv4Addr::LOCALHOST, 8080))
        );
    }

    #[tokio::test]
    async fn open_binds_loopback_and_rejects_occupied_port() {
        let occupied = StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let busy_port = occupied.local_addr().unwrap().port();

        let listeners = Listeners::new();
        let err = listeners.open(busy_port, Router::new()).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);

        drop(occupied);
        listeners.open(busy_port, Router::new()).unwrap();
        TcpStream::connect((Ipv4Addr::LOCALHOST, busy_port))
            .await
            .unwrap();
        listeners.shutdown().await.unwrap();
    }

    const TEST_TIMEOUT: Duration = Duration::from_secs(3);
    const RESPONSE: &str = "response complete";

    fn free_port() -> u16 {
        StdTcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn blocked_router() -> (
        Router,
        Arc<tokio::sync::Semaphore>,
        Arc<tokio::sync::Notify>,
    ) {
        let started = Arc::new(tokio::sync::Semaphore::new(0));
        let release = Arc::new(tokio::sync::Notify::new());
        let router = Router::new().route(
            "/",
            axum::routing::get({
                let started = started.clone();
                let release = release.clone();
                move || async move {
                    let released = release.notified();
                    tokio::pin!(released);
                    released.as_mut().enable();
                    started.add_permits(1);
                    released.await;
                    RESPONSE
                }
            }),
        );
        (router, started, release)
    }

    async fn request(port: u16) -> TcpStream {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        stream
    }

    async fn wait_for_requests(started: &tokio::sync::Semaphore, count: u32) {
        timeout(TEST_TIMEOUT, started.acquire_many(count))
            .await
            .unwrap()
            .unwrap()
            .forget();
    }

    async fn close(listeners: &Listeners, port: u16) {
        timeout(TEST_TIMEOUT, listeners.close_port(port))
            .await
            .unwrap()
            .unwrap();
    }

    async fn assert_complete_response(mut stream: TcpStream) {
        let mut response = String::new();
        timeout(TEST_TIMEOUT, stream.read_to_string(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
        assert_eq!(response.split_once("\r\n\r\n").unwrap().1, RESPONSE);
    }

    #[tokio::test]
    async fn close_port_releases_listener_before_response_finishes() {
        let listeners = Listeners::new();
        let port = free_port();
        let (router, started, release) = blocked_router();
        listeners.open(port, router).unwrap();
        let stream = request(port).await;
        wait_for_requests(&started, 1).await;

        close(&listeners, port).await;
        assert_eq!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .unwrap_err()
                .kind(),
            io::ErrorKind::ConnectionRefused
        );
        listeners.open(port, Router::new()).unwrap();
        release.notify_waiters();
        assert_complete_response(stream).await;
        listeners.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn close_port_drains_both_in_flight_requests() {
        let listeners = Listeners::new();
        let port = free_port();
        let (router, started, release) = blocked_router();
        listeners.open(port, router).unwrap();
        let first = request(port).await;
        let second = request(port).await;
        wait_for_requests(&started, 2).await;

        close(&listeners, port).await;
        release.notify_waiters();
        tokio::join!(
            assert_complete_response(first),
            assert_complete_response(second)
        );
        listeners.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn close_port_disconnects_idle_keep_alive() {
        let listeners = Listeners::new();
        let port = free_port();
        listeners
            .open(
                port,
                Router::new().route("/", axum::routing::get(|| async { RESPONSE })),
            )
            .unwrap();
        let mut stream = request(port).await;
        let mut response = BufReader::new(&mut stream);
        let mut line = String::new();
        timeout(TEST_TIMEOUT, async {
            loop {
                line.clear();
                assert_ne!(response.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            let mut body = [0; RESPONSE.len()];
            response.read_exact(&mut body).await.unwrap();
            assert_eq!(body, RESPONSE.as_bytes());
        })
        .await
        .unwrap();

        close(&listeners, port).await;
        assert_eq!(
            timeout(TEST_TIMEOUT, stream.read_u8())
                .await
                .unwrap()
                .unwrap_err()
                .kind(),
            io::ErrorKind::UnexpectedEof
        );
        listeners.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn close_port_forces_disconnect_at_its_deadline() {
        let mut listeners = Listeners::new();
        let limit = Duration::from_millis(100);
        Arc::get_mut(&mut listeners.inner)
            .unwrap()
            .close_port_response_timeout = limit;
        let port = free_port();
        let (router, started, _release) = blocked_router();
        listeners.open(port, router).unwrap();
        let mut stream = request(port).await;
        wait_for_requests(&started, 1).await;

        let started_closing = Instant::now();
        close(&listeners, port).await;
        let mut response = Vec::new();
        timeout(TEST_TIMEOUT, stream.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.is_empty());
        assert!(started_closing.elapsed() >= limit);
        listeners.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn shutdown_ends_old_port_drains_and_bounds_open_port_drains() {
        let mut listeners = Listeners::new();
        Arc::get_mut(&mut listeners.inner)
            .unwrap()
            .shutdown_response_timeout = Duration::from_millis(100);
        let old_port = free_port();
        let (router, started, _release) = blocked_router();
        listeners.open(old_port, router.clone()).unwrap();
        let new_port = free_port();
        listeners.open(new_port, router).unwrap();
        let mut old = request(old_port).await;
        let mut new = request(new_port).await;
        wait_for_requests(&started, 2).await;

        close(&listeners, old_port).await;
        assert_eq!(listeners.inner.draining_tasks.len(), 1);
        timeout(TEST_TIMEOUT, listeners.shutdown())
            .await
            .unwrap()
            .unwrap();
        assert!(listeners.inner.draining_tasks.is_empty());
        for stream in [&mut old, &mut new] {
            let mut response = Vec::new();
            timeout(TEST_TIMEOUT, stream.read_to_end(&mut response))
                .await
                .unwrap()
                .unwrap();
            assert!(response.is_empty());
        }
    }

    #[tokio::test]
    async fn close_port_response_can_outlast_shutdown_limit() {
        let mut listeners = Listeners::new();
        let limit = Duration::from_millis(50);
        Arc::get_mut(&mut listeners.inner)
            .unwrap()
            .shutdown_response_timeout = limit;
        let port = free_port();
        let (router, started, release) = blocked_router();
        listeners.open(port, router).unwrap();
        let mut stream = request(port).await;
        wait_for_requests(&started, 1).await;

        close(&listeners, port).await;
        assert!(timeout(limit + limit, stream.read_u8()).await.is_err());
        release.notify_waiters();
        assert_complete_response(stream).await;
        listeners.shutdown().await.unwrap();
    }
}
