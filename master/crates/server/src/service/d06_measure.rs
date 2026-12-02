//! 在 master/ 运行：cargo test -p pikalot-server service::d06_measure::measure_reference -- --ignored --exact --nocapture
//! 可通过 D06_NODES、D06_TARGETS、D06_VISITORS、D06_POLL_SECS、D06_SECONDS 调整规模。
//! D06_SMOKE=1 缩短历史夹具与冷请求采样，且只验证流程，不输出测量值。

use super::*;
use axum::Extension;
use futures_util::{SinkExt, StreamExt};
use pikalot_core::storage::{initialize, InitOptions, MAIN_DB_FILENAME};
use pikalot_protocol::{envelope::Payload, Envelope, Hello, HostInfo, Metrics, ProbeResult};
use prost::Message;
use std::{
    net::SocketAddr,
    path::Path,
    process::{Child, Command},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::{sleep, sleep_until, timeout},
};
use tokio_tungstenite::{connect_async, tungstenite::Message as Frame};

const LIVE: &str = "/data/v1/live.json";
const PRESENCE: &str = "/api/v1/presence";
const EXTENSIONS: &[&str] = &["netcard", "traffic"];
const HEARTBEAT: Duration = Duration::from_secs(30);
const EXTENSION_PERIOD: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
struct Scale {
    nodes: u64,
    targets: u64,
    visitors: u64,
    poll: u64,
    seconds: u64,
    smoke: bool,
}

impl Scale {
    fn read() -> Result<Self> {
        fn positive(key: &str, default: u64) -> Result<u64> {
            let n = match std::env::var(key) {
                Ok(value) => value.parse()?,
                Err(std::env::VarError::NotPresent) => default,
                Err(error) => return Err(error.into()),
            };
            if n == 0 {
                return Err(format!("{key} 必须大于零").into());
            }
            Ok(n)
        }
        Ok(Self {
            nodes: positive("D06_NODES", 25)?,
            targets: positive("D06_TARGETS", 20)?,
            visitors: positive("D06_VISITORS", 500)?,
            poll: positive("D06_POLL_SECS", 3)?,
            seconds: positive("D06_SECONDS", 180)?,
            smoke: std::env::var("D06_SMOKE").as_deref() == Ok("1"),
        })
    }
}

struct Response {
    status: u16,
    headers: String,
    body: Vec<u8>,
    bytes: usize,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }

    fn expect(self, expected: &[u16], path: &str) -> Result<Self> {
        if expected.contains(&self.status) {
            Ok(self)
        } else {
            Err(format!("{path} 返回 HTTP {}", self.status).into())
        }
    }

    fn br_bytes(&self) -> Result<usize> {
        if self.header("content-encoding") != Some("br") {
            return Err("响应未使用 br".into());
        }
        Ok(self.body.len())
    }
}

async fn http_request(
    addr: SocketAddr,
    path: &str,
    headers: &str,
    post: Option<&str>,
) -> Result<Response> {
    timeout(Duration::from_secs(30), async {
        let mut conn = TcpStream::connect(addr).await?;
        let method = if post.is_some() { "POST" } else { "GET" };
        let body = post.unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            body.len()
        );
        conn.write_all(request.as_bytes()).await?;
        let mut raw = Vec::new();
        conn.read_to_end(&mut raw).await?;
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("缺少 HTTP 响应头")?;
        let headers = std::str::from_utf8(&raw[..split])?.to_owned();
        let status = headers.split_whitespace().nth(1).ok_or("缺少 HTTP 状态码")?.parse()?;
        Ok(Response { status, headers, body: raw[split + 4..].to_vec(), bytes: raw.len() })
    }).await?
}

struct VisitorConnection {
    addr: SocketAddr,
    tcp: BufReader<TcpStream>,
}

impl VisitorConnection {
    async fn open(addr: SocketAddr) -> Result<Self> {
        Ok(Self {
            addr,
            tcp: BufReader::new(TcpStream::connect(addr).await?),
        })
    }

    async fn request(&mut self, path: &str, headers: &str, post: Option<&str>) -> Result<Response> {
        timeout(Duration::from_secs(30), async {
            let method = if post.is_some() { "POST" } else { "GET" };
            let body = post.unwrap_or_default();
            let request = format!(
                "{method} {path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\n{headers}\r\n{body}",
                self.addr,
                body.len()
            );
            self.tcp.write_all(request.as_bytes()).await?;
            let mut headers = String::new();
            loop {
                let offset = headers.len();
                if self.tcp.read_line(&mut headers).await? == 0 {
                    return Err("访客连接在响应头结束前关闭".into());
                }
                if &headers[offset..] == "\r\n" {
                    break;
                }
            }
            let status = headers
                .split_whitespace()
                .nth(1)
                .ok_or("缺少 HTTP 状态码")?
                .parse()?;
            let mut response = Response {
                status,
                bytes: headers.len(),
                headers,
                body: Vec::new(),
            };
            // 公开文件预压缩并带 Content-Length。304 和 204 没有正文。
            if !matches!(status, 204 | 304) {
                let length = response
                    .header("content-length")
                    .ok_or("响应缺少 Content-Length")?
                    .parse()?;
                response.body.resize(length, 0);
                self.tcp.read_exact(&mut response.body).await?;
                response.bytes += length;
            }
            Ok(response)
        })
        .await?
    }
}

const BR: &str = "Accept-Encoding: br\r\n";

async fn seed(db: &Database, scale: Scale) -> Result<()> {
    let minutes = if scale.smoke { 10 } else { 43_200 };
    let now = chrono::Utc::now().timestamp_millis();
    db.write(move |tx| {
        for id in 1..=scale.nodes {
            tx.execute(
                "INSERT INTO nodes (id, uuid, owner_id, name) VALUES (?1, ?2, 1, ?3)",
                (i64::try_from(id)?, uuid(id), format!("参考节点 {id}")),
            )?;
            pikalot_ext_traffic::save_config(tx, i64::try_from(id)?, &pikalot_ext_traffic::Config {
                quota_bytes: Some(1_000_000_000_000),
                direction: pikalot_ext_traffic::Direction::Both,
                reset_day: 1,
                expires_on: Some("2099-01-01".into()),
                count_from: now - 86_400_000,
            })?;
        }
        for id in 1..=scale.targets {
            tx.execute(
                "INSERT INTO services (id, owner_id, name, target, created_at, updated_at)
                        VALUES (?1, 1, ?2, ?3, 0, 0)",
                (
                    i64::try_from(id)?,
                    format!("参考目标 {id}"),
                    format!("https://example.com/{id}"),
                ),
            )?;
        }
        // 只为历史测量节点填充历史，每目标每分钟一条（30 秒探测，两次平均）。
        tx.execute(
            "WITH RECURSIVE minutes(n) AS (
                VALUES (1) UNION ALL SELECT n + 1 FROM minutes WHERE n < ?2
             )
             INSERT INTO probe_records (node_id, ts, service_id, latency_ms)
             SELECT 1, ?1 - n * 60000, s.id, 10.0 + (n * 17 + s.id * 13) % 2000 / 100.0
             FROM minutes CROSS JOIN services s",
            (now, minutes),
        )?;
        let groups = serde_json::json!([
            {"key":"ct","name":"电信","service_ids":(1..=scale.targets).step_by(3).collect::<Vec<_>>()},
            {"key":"cu","name":"联通","service_ids":(2..=scale.targets).step_by(3).collect::<Vec<_>>()},
            {"key":"cm","name":"移动","service_ids":(3..=scale.targets).step_by(3).collect::<Vec<_>>()},
        ]);
        tx.execute("UPDATE ext_netcard_settings SET groups = ?1 WHERE id = 1", [groups.to_string()])?;
        pikalot_ext_netcard::set_enabled(tx, true)?;
        pikalot_ext_traffic::set_enabled(tx, true)?;
        Ok(())
    })
    .await
}

fn uuid(id: u64) -> String {
    format!("00000000-0000-4000-8000-{id:012x}")
}

async fn history(
    addr: SocketAddr,
    store: &snapshot::SnapshotStore,
    cookie: &str,
    smoke: bool,
) -> Result<()> {
    let public = "/data/v1/node/1/net-1d.json";
    for (range, path, headers) in [
        ("1d 公开", public.to_owned(), BR.to_owned()),
        (
            "7d 认证",
            "/api/v1/nodes/1/net?range=7d".to_owned(),
            format!("{BR}Cookie: {cookie}\r\n"),
        ),
        (
            "30d 认证",
            "/api/v1/nodes/1/net?range=30d".to_owned(),
            format!("{BR}Cookie: {cookie}\r\n"),
        ),
    ] {
        let mut times = Vec::new();
        let mut br_size = None;
        for _ in 0..if smoke { 1 } else { 20 } {
            store.evict_node_history(1);
            let start = Instant::now();
            let response = http_request(addr, &path, &headers, None)
                .await?
                .expect(&[200], &path)?;
            times.push(start.elapsed());
            if path == public {
                br_size = Some(response.br_bytes()?);
            }
        }
        if !smoke {
            times.sort_unstable();
            let p95 = times[(times.len() * 95).div_ceil(100) - 1];
            println!(
                "历史 {range}，主控缓存未命中，回环 HTTP P95 {:.3} ms",
                p95.as_secs_f64() * 1000.0
            );
            if let Some(bytes) = br_size {
                println!("单节点 1 天公开历史 br 正文 {bytes} B");
            }
        }
    }
    Ok(())
}

async fn server(dir: &Path, scale: Scale) -> Result<()> {
    let path = dir.join(MAIN_DB_FILENAME);
    initialize(
        &path,
        &extensions::migration_groups(),
        InitOptions {
            panel_port: 8008,
            agent_address: "example.com:8008",
            agent_tls: false,
            site_name: "D06 参考测量",
            admin_user: "admin",
            password: Some("d06-test-password"),
        },
    )?;
    let db = Arc::new(Database::open(path)?);
    seed(&db, scale).await?;
    let auth = account::AuthContext::new(db.clone());
    let local = "127.0.0.1";
    let session =
        pikalot_core::account::login(&db, "admin", "d06-test-password", local, auth.now_ms())
            .await
            .map_err(|error| format!("测试管理员登录失败：{error:?}"))?;
    let secret: String = db
        .read(|conn| {
            Ok(
                conn.query_row("SELECT agent_secret FROM users WHERE id = 1", [], |row| {
                    row.get(0)
                })?,
            )
        })
        .await?;
    let hub = agent::AgentHub::new(db.clone());
    hub.load_from_db().await?;
    let store = snapshot::SnapshotStore::new(db.clone(), hub.clone(), scale.poll);
    store.refresh_once().await?;
    let listener = TcpListener::bind((local, 0)).await?;
    let addr = listener.local_addr()?;
    let stop = CancellationToken::new();
    let events = pikalot_core::monitoring::MonitoringEvents::default();
    let probes = probe_scheduler::start(db.clone(), hub.clone(), &events, 2, stop.clone(), None);
    let (netcard, netcard_task) =
        ext_netcard::NetcardService::start(db.clone(), &events, store.netcard_open(), stop.clone());
    let traffic = Arc::new(ext_traffic::TrafficRecorder::load_from_db(&db).await?);
    hub.register_metrics_sink(traffic.clone());
    hub.register_metrics_sink(Arc::new(
        super::traffic::TrafficRecorder::load_from_db(&db, hub.now_ms()).await?,
    ));
    let router = http::finish(
        ext_traffic::mount(ext_netcard::mount(presence::mount(realtime::mount(
            data::mount(agent::mount(http::routes())),
        ))))
        .layer(Extension(hub.clone()))
        .layer(Extension(listeners::PortClosing(stop.clone())))
        .layer(Extension(listeners::LocalPort(addr.port())))
        .layer(Extension(store.presence().clone()))
        .layer(Extension(store.clone()))
        .layer(Extension(netcard))
        .layer(Extension(traffic)),
        http::ClientIps::new(
            vec!["127.0.0.1/32".parse()?],
            http::IpSource::new(false, "x-d06-client-ip".into())?,
            http::IpSource::new(true, String::new())?,
        ),
    )
    .layer(Extension(auth));
    let serve_stop = stop.clone();
    let server_task = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(serve_stop.cancelled_owned())
        .await
    });
    let snap_task = tokio::spawn(store.clone().run_loop(stop.clone()));
    let flush_task = tokio::spawn(hub.clone().run_flush_loop(stop.clone()));
    let result = async {
        history(
            addr,
            &store,
            &format!("{}={}", account::SESSION_COOKIE_NAME, session.token),
            scale.smoke,
        )
        .await?;
        std::fs::write(dir.join("ready.tmp"), format!("{addr}\n{secret}"))?;
        std::fs::rename(dir.join("ready.tmp"), dir.join("ready"))?;
        while !dir.join("stop").exists() {
            sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }
    .await;
    stop.cancel();
    hub.shutdown().await;
    server_task.await??;
    probes.await?;
    netcard_task.await?;
    snap_task.await?;
    flush_task.await?;
    drop(store);
    drop(hub);
    Arc::into_inner(db).ok_or("数据库仍被持有")?.close().await?;
    result
}

struct ServerProcess(Child);

impl Drop for ServerProcess {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

async fn ready(child: &mut Child, dir: &Path) -> Result<(SocketAddr, String)> {
    timeout(Duration::from_secs(180), async {
        loop {
            if let Some(status) = child.try_wait()? {
                return Err(format!("主控提前退出：{status}").into());
            }
            if dir.join("ready").exists() {
                let ready = std::fs::read_to_string(dir.join("ready"))?;
                let (addr, secret) = ready.split_once('\n').ok_or("主控就绪文件格式错误")?;
                return Ok((addr.parse()?, secret.to_owned()));
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await?
}

async fn node(
    addr: SocketAddr,
    id: u64,
    secret: String,
    ready: tokio::sync::oneshot::Sender<()>,
    stop: CancellationToken,
    window: tokio::sync::watch::Receiver<Option<(Instant, Instant)>>,
) -> Result<(usize, usize)> {
    let (mut ws, _) = connect_async(format!("ws://{addr}/agent/v1/ws")).await?;
    let frame = |payload| {
        Envelope {
            payload: Some(payload),
        }
        .encode_to_vec()
    };
    ws.send(Frame::Binary(
        frame(Payload::Hello(Hello {
            protocol_version: agent::master_protocol_version(),
            agent_version: "0.1.0".into(),
            os: "linux".into(),
            arch: "x86_64".into(),
            secret,
            uuid: uuid(id),
            server_address: addr.to_string(),
            ..Hello::default()
        }))
        .into(),
    ))
    .await?;
    match ws.next().await.transpose()? {
        Some(Frame::Binary(bytes))
            if matches!(
                Envelope::decode(bytes.as_ref())?.payload,
                Some(Payload::Welcome(_))
            ) => {}
        other => return Err(format!("节点 {id} 握手失败：{other:?}").into()),
    }
    ws.send(Frame::Binary(
        frame(Payload::HostInfo(HostInfo {
            platform: "Debian".into(),
            platform_version: "12".into(),
            cpu_model: "Example CPU".into(),
            cpu_cores: 2,
            mem_total: 2_000_000_000,
            disk_total: 20_000_000_000,
            ..HostInfo::default()
        }))
        .into(),
    ))
    .await?;
    ready.send(()).map_err(|()| "节点就绪接收端已关闭")?;
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut count = 0;
    let mut protobuf = 0;
    let mut wire = 0;
    let in_window = || {
        let now = Instant::now();
        window
            .borrow()
            .is_some_and(|(start, end)| start <= now && now < end)
    };
    loop {
        let payload = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            _ = tick.tick() => {
                count += 1;
                Payload::Metrics(Metrics {
                    cpu: (id + count) as f64 % 100.0,
                    mem_used: 500_000_000 + id * 100_000,
                    disk_used: 5_000_000_000,
                    net_up_speed: 1000.0,
                    net_down_speed: 2000.0,
                    net_up_total: count * 3000,
                    net_down_total: count * 6000,
                    uptime: count * 3,
                    load1: Some(0.25),
                    process_count: Some(50),
                    ..Metrics::default()
                })
            }
            incoming = ws.next() => match incoming.transpose()? {
                Some(Frame::Binary(bytes)) => match Envelope::decode(bytes)?.payload {
                    Some(Payload::ProbeTask(task)) => Payload::ProbeResult(ProbeResult {
                        task_id: task.task_id,
                        service_id: task.service_id,
                        success: true,
                        latency_ms: Some(10.0 + (id + task.service_id) as f64 / 10.0),
                        ..ProbeResult::default()
                    }),
                    _ => continue,
                },
                Some(Frame::Ping(body)) => {
                    ws.flush().await?;
                    if in_window() { wire += body.len() + 6; }
                    continue;
                }
                Some(Frame::Close(_)) | None => return Err("主控提前关闭节点连接".into()),
                Some(_) => continue,
            },
        };
        let body = frame(payload);
        if in_window() {
            protobuf += body.len();
            wire += body.len()
                + if body.len() <= 125 {
                    6
                } else if body.len() <= 65535 {
                    8
                } else {
                    14
                };
        }
        ws.send(Frame::Binary(body.into())).await?;
    }
    ws.close(None).await?;
    Ok((protobuf, wire))
}

#[derive(Default)]
struct Traffic {
    live: usize,
    presence: usize,
    extensions: usize,
    heartbeats: u64,
}

async fn visitor(
    addr: SocketAddr,
    id: u64,
    start: Instant,
    end: Instant,
    poll_secs: u64,
    extensions: Vec<String>,
) -> Result<Traffic> {
    let mut conn = VisitorConnection::open(addr).await?;
    let period = Duration::from_secs(poll_secs);
    let phase = Duration::from_millis(id.wrapping_mul(109) % 600);
    let mut live = start + phase;
    let mut heartbeat = live;
    let mut extension = live;
    let mut traffic = Traffic::default();
    // 给每页一个文档保留地址，经过回环可信代理头，避免把所有页计入同一来源。
    let source = std::net::Ipv6Addr::from((0x2001_0db8_u128 << 96) | u128::from(id));
    let header = format!("X-D06-Client-IP: {source}\r\nContent-Type: application/json\r\n");
    let page_id = format!("{id:032x}");
    let beat = format!(r#"{{"page_id":"{page_id}"}}"#);
    let leave = format!(r#"{{"page_id":"{page_id}","leave":true}}"#);
    let mut etag = String::new();
    let mut meta_hash = String::new();
    let mut sent = false;
    loop {
        let due = live.min(heartbeat).min(extension);
        sleep_until(due.min(end)).await;
        if Instant::now() >= end {
            break;
        }
        if due == heartbeat {
            traffic.presence += conn
                .request(PRESENCE, &header, Some(&beat))
                .await?
                .expect(&[204], PRESENCE)?
                .bytes;
            traffic.heartbeats += 1;
            sent = true;
            heartbeat += HEARTBEAT;
        } else if due == extension {
            for path in &extensions {
                traffic.extensions += conn
                    .request(path, BR, None)
                    .await?
                    .expect(&[200], path)?
                    .bytes;
            }
            extension += EXTENSION_PERIOD;
        } else {
            let response = conn
                .request(LIVE, &format!("{BR}{etag}"), None)
                .await?
                .expect(&[200, 304], LIVE)?;
            traffic.live += response.bytes;
            if response.status == 200 {
                let mut plain = Vec::new();
                std::io::Read::read_to_end(
                    &mut brotli::Decompressor::new(response.body.as_slice(), 4096),
                    &mut plain,
                )?;
                let live_data: serde_json::Value = serde_json::from_slice(&plain)?;
                let new_hash = live_data["meta"].as_str().ok_or("实时快照缺少 meta 哈希")?;
                if new_hash != meta_hash {
                    if new_hash.len() != 16 || !new_hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                        return Err("实时快照的 meta 哈希无效".into());
                    }
                    let path = format!("/data/v1/meta/{new_hash}.json");
                    conn.request(&path, BR, None).await?.expect(&[200], &path)?;
                    meta_hash = new_hash.to_owned();
                }
            }
            if let Some(tag) = response.header("etag") {
                etag = format!("If-None-Match: {tag}\r\n");
            }
            let jitter = Duration::from_millis((id.wrapping_mul(31) + traffic.live as u64) % 120);
            live = Instant::now() + period + jitter;
        }
    }
    if sent {
        conn.request(PRESENCE, &header, Some(&leave))
            .await?
            .expect(&[204], PRESENCE)?;
    }
    Ok(traffic)
}

#[cfg(windows)]
fn process_cpu(child: &Child) -> Result<Duration> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessTimes(
            process: *mut c_void,
            created: *mut FileTime,
            exited: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let [mut created, mut exited, mut kernel, mut user] =
        std::array::from_fn(|_| FileTime::default());
    // 子进程句柄保持打开，四个输出参数各指向独立的 FILETIME。
    if unsafe {
        GetProcessTimes(
            child.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } == 0
    {
        return Err(io::Error::last_os_error().into());
    }
    let ticks = |time: FileTime| (u64::from(time.high) << 32) | u64::from(time.low);
    Ok(Duration::from_nanos((ticks(kernel) + ticks(user)) * 100))
}

#[cfg(target_os = "linux")]
fn process_cpu(child: &Child) -> Result<Duration> {
    unsafe extern "C" {
        fn sysconf(name: std::ffi::c_int) -> std::ffi::c_long;
    }
    // Linux 的 _SC_CLK_TCK。/proc 的 utime、stime 以该频率计数。
    let hz = unsafe { sysconf(2) };
    if hz <= 0 {
        return Err("无法读取 Linux 进程 CPU 时钟频率".into());
    }
    let stat = std::fs::read_to_string(format!("/proc/{}/stat", child.id()))?;
    let (_, fields) = stat.rsplit_once(')').ok_or("进程 stat 格式错误")?;
    let mut fields = fields.split_whitespace().skip(11);
    let user: u64 = fields.next().ok_or("缺少 utime")?.parse()?;
    let kernel: u64 = fields.next().ok_or("缺少 stime")?.parse()?;
    Ok(Duration::from_secs_f64((user + kernel) as f64 / hz as f64))
}

#[cfg(windows)]
fn process_rss(child: &Child) -> Result<u64> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        size: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        peak_paged_pool: usize,
        paged_pool: usize,
        peak_nonpaged_pool: usize,
        nonpaged_pool: usize,
        pagefile: usize,
        peak_pagefile: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32GetProcessMemoryInfo(process: *mut c_void, info: *mut Counters, size: u32) -> i32;
    }
    let size = u32::try_from(std::mem::size_of::<Counters>())?;
    let mut counters = Counters {
        size,
        ..Counters::default()
    };
    // 子进程句柄仍有效，输出缓冲区按 PROCESS_MEMORY_COUNTERS 布局。
    if unsafe { K32GetProcessMemoryInfo(child.as_raw_handle(), &mut counters, size) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(u64::try_from(counters.working_set)?)
}

#[cfg(target_os = "linux")]
fn process_rss(child: &Child) -> Result<u64> {
    let status = std::fs::read_to_string(format!("/proc/{}/status", child.id()))?;
    let kib: u64 = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))
        .and_then(|field| field.split_whitespace().next())
        .ok_or("缺少进程 VmRSS")?
        .parse()?;
    Ok(kib * 1024)
}

async fn drive(child: &mut Child, dir: &Path, scale: Scale) -> Result<()> {
    let (addr, secret) = ready(child, dir).await?;
    let idle_at = Instant::now();
    let idle_cpu = process_cpu(child)?;
    sleep(Duration::from_secs(if scale.smoke { 1 } else { 10 })).await;
    let idle_ratio =
        (process_cpu(child)? - idle_cpu).as_secs_f64() / idle_at.elapsed().as_secs_f64();

    let stop = CancellationToken::new();
    let mut nodes = JoinSet::new();
    let mut connected = Vec::new();
    let (set_window, window) = tokio::sync::watch::channel(None);
    for id in 1..=scale.nodes {
        let (send, recv) = tokio::sync::oneshot::channel();
        nodes.spawn(node(
            addr,
            id,
            secret.clone(),
            send,
            stop.clone(),
            window.clone(),
        ));
        connected.push(recv);
    }
    timeout(Duration::from_secs(15), async {
        for recv in connected {
            recv.await?;
        }
        Ok::<_, tokio::sync::oneshot::error::RecvError>(())
    })
    .await??;

    // 等待快照生成一次，使体积样本包含节点实际状态。
    sleep(Duration::from_secs(scale.poll)).await;
    let live_size = http_request(addr, LIVE, BR, None)
        .await?
        .expect(&[200], LIVE)?
        .br_bytes()?;
    let mut extensions = Vec::new();
    for module in EXTENSIONS {
        let path = format!("/data/v1/ext/{module}.json");
        let response = http_request(addr, &path, BR, None).await?;
        match response.status {
            200 => {
                let size = response.br_bytes()?;
                if !scale.smoke {
                    println!("{path} br 正文 {size} B");
                }
                extensions.push(path);
            }
            _ => {
                response.expect(&[200], &path)?;
            }
        }
    }

    let start = Instant::now() + Duration::from_millis(200);
    let end = start + Duration::from_secs(scale.seconds);
    set_window.send(Some((start, end)))?;
    let mut visitors = JoinSet::new();
    for id in 0..scale.visitors {
        visitors.spawn(visitor(
            addr,
            id,
            start,
            end,
            scale.poll,
            extensions.clone(),
        ));
    }
    sleep_until(start).await;
    let cpu_before = process_cpu(child)?;
    sleep_until(end).await;
    let cpu_after = process_cpu(child)?;
    let rss = process_rss(child)?;
    stop.cancel();
    let mut traffic = Traffic::default();
    while let Some(result) = visitors.join_next().await {
        let sample = result??;
        traffic.live += sample.live;
        traffic.presence += sample.presence;
        traffic.extensions += sample.extensions;
        traffic.heartbeats += sample.heartbeats;
    }
    let mut protobuf = 0;
    let mut wire = 0;
    while let Some(result) = nodes.join_next().await {
        let (node_protobuf, node_wire) = result??;
        protobuf += node_protobuf;
        wire += node_wire;
    }

    if !scale.smoke {
        let seconds = scale.seconds as f64;
        let visitor_seconds = seconds * scale.visitors as f64;
        let node_seconds = seconds * scale.nodes as f64;
        println!("live.json br 正文 {live_size} B");
        println!(
            "每访客 HTTP 下行（含响应头） live {:.2}、心跳 {:.2}、扩展 {:.2} B/s",
            traffic.live as f64 / visitor_seconds,
            traffic.presence as f64 / visitor_seconds,
            traffic.extensions as f64 / visitor_seconds
        );
        println!(
            "直连主控 HTTP 出口 {:.2} B/s；主控 CPU {:.2}% 单核；空闲 CPU {:.2}% 单核",
            (traffic.live + traffic.presence + traffic.extensions) as f64 / seconds,
            (cpu_after - cpu_before).as_secs_f64() / seconds * 100.0,
            idle_ratio * 100.0
        );
        println!(
            "在线心跳 {:.2} 请求/s（节奏估算 {:.2} 请求/s）",
            traffic.heartbeats as f64 / seconds,
            scale.visitors as f64 / 30.0
        );
        println!(
            "单模拟节点上行 {:.2} B/s Protobuf、{:.2} B/s WebSocket 帧（不含握手和 TCP/IP）",
            protobuf as f64 / node_seconds,
            wire as f64 / node_seconds
        );
        println!("CDN 回源频率未测：仅使用回环直连。真实浏览器未测：使用 HTTP 访客模拟。");
        println!("真实节点 CPU 和常驻内存未测：模拟端不运行节点采集程序。");
        println!("主控负载结束时常驻内存 {rss} B");
        println!(
            "HTTP 每访客复用连接；持续下行与出口仅计 live、心跳和扩展响应，排除 meta、注销和 TCP/IP。历史仅为节点 1 预填。"
        );
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "仅手动运行 D06 回环测量"]
async fn measure_reference() -> Result<()> {
    let scale = Scale::read()?;
    if let Some(dir) = std::env::var_os("D06_INTERNAL_SERVER_DIR") {
        return server(Path::new(&dir), scale).await;
    }
    let dir = tempfile::tempdir()?;
    let mut server = ServerProcess(
        Command::new(std::env::current_exe()?)
            .args([
                "service::d06_measure::measure_reference",
                "--ignored",
                "--exact",
                "--nocapture",
            ])
            .env("D06_INTERNAL_SERVER_DIR", dir.path())
            .spawn()?,
    );
    drive(&mut server.0, dir.path(), scale).await?;
    std::fs::write(dir.path().join("stop"), "")?;
    let status = timeout(Duration::from_secs(15), async {
        loop {
            if let Some(status) = server.0.try_wait()? {
                return Ok::<_, io::Error>(status);
            }
            sleep(Duration::from_millis(50)).await;
        }
    })
    .await??;
    if !status.success() {
        return Err(format!("主控退出：{status}").into());
    }
    drop(server);
    dir.close()?;
    if scale.smoke {
        println!("D06 冒烟完成，主控已退出，临时目录已删除");
    }
    Ok(())
}
