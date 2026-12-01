use pikalot_core::{
    geo::{self, GeoResult},
    storage::Database,
};
use std::{
    collections::{hash_map::Entry, HashMap},
    fs::{self, OpenOptions},
    future::Future,
    io,
    net::IpAddr,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;

const LOOKUP_LIMIT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq)]
pub(super) enum RefreshError {
    MissingNode,
    MissingIp,
    Upstream,
    Internal,
    Stopped,
}

type Refresh = Result<GeoResult, RefreshError>;

#[derive(Default)]
struct Pending {
    reported: Option<IpAddr>,
    revision: u64,
    waiters: Vec<oneshot::Sender<Refresh>>,
}

#[derive(Clone)]
pub(super) struct GeoService {
    queue: mpsc::UnboundedSender<i64>,
    pending: Arc<Mutex<HashMap<i64, Pending>>>,
    missing_nexttrace_warned: Arc<AtomicBool>,
}

impl GeoService {
    pub(super) fn start(
        database: Arc<Database>,
        stop: CancellationToken,
    ) -> (Self, JoinHandle<()>) {
        Self::spawn(database, stop, LOOKUP_LIMIT, nexttrace)
    }

    #[cfg(test)]
    pub(super) fn spawn_for_test<F>(
        database: Arc<Database>,
        stop: CancellationToken,
        query: impl Fn(IpAddr) -> F + Send + Sync + 'static,
    ) -> (Self, JoinHandle<()>)
    where
        F: Future<Output = io::Result<String>> + Send,
    {
        Self::spawn(database, stop, LOOKUP_LIMIT, query)
    }

    fn spawn<F>(
        database: Arc<Database>,
        stop: CancellationToken,
        limit: Duration,
        query: impl Fn(IpAddr) -> F + Send + Sync + 'static,
    ) -> (Self, JoinHandle<()>)
    where
        F: Future<Output = io::Result<String>> + Send,
    {
        let (queue, mut jobs) = mpsc::unbounded_channel();
        let service = Self {
            queue,
            pending: Default::default(),
            missing_nexttrace_warned: Default::default(),
        };
        let worker = service.clone();
        let task = tokio::spawn(async move {
            tokio::select! {
                biased;
                () = stop.cancelled() => {},
                () = async {
                    while let Some(id) = jobs.recv().await {
                        worker.run_one(&database, id, limit, &query).await;
                    }
                } => {},
            }
            jobs.close();
            worker.pending.lock().unwrap().clear();
        });
        (service, task)
    }

    /// 在公网地址写入提交后通知，包括目标地址未变的重复上报。
    pub(super) fn report(&self, id: i64, ip: Option<IpAddr>) {
        match self.pending.lock().unwrap().entry(id) {
            Entry::Occupied(mut slot) => {
                let slot = slot.get_mut();
                if slot.reported != ip {
                    slot.reported = ip;
                    slot.revision += 1;
                }
            }
            Entry::Vacant(slot) if ip.is_some() && self.queue.send(id).is_ok() => {
                slot.insert(Pending {
                    reported: ip,
                    ..Pending::default()
                });
            }
            Entry::Vacant(_) => {}
        }
    }

    pub(super) async fn refresh(&self, id: i64) -> Refresh {
        let (reply, result) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap();
            match pending.entry(id) {
                Entry::Occupied(mut slot) => slot.get_mut().waiters.push(reply),
                Entry::Vacant(slot) => {
                    self.queue.send(id).map_err(|_| RefreshError::Stopped)?;
                    slot.insert(Pending {
                        waiters: vec![reply],
                        ..Pending::default()
                    });
                }
            }
        }
        result.await.unwrap_or(Err(RefreshError::Stopped))
    }

    #[cfg(test)]
    pub(super) async fn wait_idle(&self, id: i64) {
        timeout(Duration::from_secs(5), async {
            while self.pending.lock().unwrap().contains_key(&id) {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
    }

    async fn run_one<F>(
        &self,
        database: &Database,
        id: i64,
        limit: Duration,
        query: &impl Fn(IpAddr) -> F,
    ) where
        F: Future<Output = io::Result<String>>,
    {
        let revision = self.pending.lock().unwrap()[&id].revision;
        let target = match geo::target(database, id, None).await {
            Ok(Some(target)) => target,
            Ok(None) => {
                self.finish(id, revision, None, Err(RefreshError::MissingNode));
                return;
            }
            Err(error) => {
                tracing::error!(node_id = id, %error, "读取地区查询目标失败");
                self.finish(id, revision, None, Err(RefreshError::Internal));
                return;
            }
        };
        {
            let mut pending = self.pending.lock().unwrap();
            let slot = &pending[&id];
            // 在同一锁内检查手动请求和移除已命中缓存的任务。
            if slot.waiters.is_empty() && target.ip == target.saved_ip {
                if slot.revision != revision && slot.reported != target.ip {
                    let _ = self.queue.send(id);
                } else {
                    pending.remove(&id);
                }
                return;
            }
        }
        let result = match target.ip {
            Some(ip) => {
                lookup(
                    database,
                    id,
                    ip,
                    limit,
                    query,
                    &self.missing_nexttrace_warned,
                )
                .await
            }
            None => Err(RefreshError::MissingIp),
        };
        self.finish(id, revision, target.ip, result);
    }

    fn finish(&self, id: i64, revision: u64, ip: Option<IpAddr>, result: Refresh) {
        let mut pending = self.pending.lock().unwrap();
        let mut slot = pending.remove(&id).unwrap();
        for waiter in slot.waiters.drain(..) {
            let _ = waiter.send(result.clone());
        }
        // 查询期间若上报了新的目标，则沿用同一个节点槽位重新排到队尾。
        if !matches!(result, Err(RefreshError::MissingNode))
            && slot.reported.is_some()
            && slot.revision != revision
            && slot.reported != ip
            && self.queue.send(id).is_ok()
        {
            pending.insert(id, slot);
        }
    }
}

async fn lookup<F>(
    database: &Database,
    id: i64,
    ip: IpAddr,
    limit: Duration,
    query: &impl Fn(IpAddr) -> F,
    missing_nexttrace_warned: &AtomicBool,
) -> Refresh
where
    F: Future<Output = io::Result<String>>,
{
    let region_detected = match timeout(limit, query(ip)).await {
        Ok(Ok(output)) => parse_region(&output).ok_or(RefreshError::Upstream)?,
        Ok(Err(error)) => {
            if should_warn(&error, missing_nexttrace_warned) {
                tracing::warn!(node_id = id, %error, "NextTrace 查询失败");
            }
            return Err(RefreshError::Upstream);
        }
        Err(_) => {
            tracing::warn!(node_id = id, "NextTrace 查询超时");
            return Err(RefreshError::Upstream);
        }
    };
    let result = GeoResult {
        region_detected,
        region_ip: ip,
        region_checked_at: chrono::Utc::now().timestamp_millis(),
    };
    match geo::save(database, id, result.clone()).await {
        Ok(true) => Ok(result),
        Ok(false) => Err(RefreshError::MissingNode),
        Err(error) => {
            tracing::error!(node_id = id, %error, "保存地区查询结果失败");
            Err(RefreshError::Internal)
        }
    }
}

fn parse_region(output: &str) -> Option<Option<&'static str>> {
    let annotation = output.lines().find_map(|line| {
        let (prefix, suffix) = line.split_once('[')?;
        prefix.trim().parse::<IpAddr>().ok()?;
        suffix.split_once(']').map(|(annotation, _)| annotation)
    })?;
    let mut fields = annotation.split(',').map(str::trim);
    let region = fields.find_map(geo::region_by_name);
    if region != Some("CN") {
        return Some(region);
    }
    let region = annotation
        .split(',')
        .map(str::trim)
        .find_map(|field| match field {
            "香港" => Some("HK"),
            "澳门" => Some("MO"),
            "台湾" | "台湾省" => Some("TW"),
            _ => None,
        });
    Some(region.or(Some("CN")))
}

static OUTPUT_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
struct MissingNextTrace(io::Error);

impl std::fmt::Display for MissingNextTrace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for MissingNextTrace {}

fn should_warn(error: &io::Error, warned: &AtomicBool) -> bool {
    if error
        .get_ref()
        .is_some_and(|cause| cause.is::<MissingNextTrace>())
    {
        !warned.swap(true, Ordering::Relaxed)
    } else {
        true
    }
}

fn classify_spawn_error(executable: &std::path::Path, error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::NotFound
        && matches!(fs::symlink_metadata(executable), Err(ref e) if e.kind() == io::ErrorKind::NotFound)
    {
        io::Error::new(io::ErrorKind::NotFound, MissingNextTrace(error))
    } else {
        error
    }
}

struct OutputFile(PathBuf);

impl Drop for OutputFile {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.0) {
            tracing::warn!(%error, "清除 NextTrace 临时输出失败");
        }
    }
}

struct LookupChild(Child);

impl Drop for LookupChild {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            // 安全：子进程在同号独立进程组中启动，负 PID 限定信号发给该组。
            unsafe { kill(-(self.0.id() as i32), 9) };
        }
        #[cfg(not(unix))]
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn nexttrace(ip: IpAddr) -> io::Result<String> {
    let executable = std::env::current_exe()?.with_file_name(if cfg!(windows) {
        "nexttrace.exe"
    } else {
        "nexttrace"
    });
    let path = std::env::temp_dir().join(format!(
        "pikalot-nexttrace-{}-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap(),
        OUTPUT_SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    // 使用普通文件收集输出，取消时没有等待子孙进程关闭管道的读任务。
    let stdout = options.open(&path)?;
    let output = OutputFile(path);
    let mut command = Command::new(&executable);
    command
        .args(["-C", "--nali", "-g", "cn"])
        .arg(ip.to_string())
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = LookupChild(
        command
            .spawn()
            .map_err(|error| classify_spawn_error(&executable, error))?,
    );
    let status = loop {
        if let Some(status) = child.0.try_wait()? {
            break status;
        }
        sleep(Duration::from_millis(25)).await;
    };
    drop(child);
    drop(command);
    if !status.success() {
        return Err(io::Error::other(format!("退出状态 {status}")));
    }
    fs::read_to_string(&output.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pikalot_core::{node, storage::migrations};
    use tokio::sync::Semaphore;

    #[test]
    fn nexttrace_annotations_match_cldr_names_by_value() {
        for (output, region) in [
            ("192.0.2.1 [AS00000, 日本, 虚构]", Some(Some("JP"))),
            ("192.0.2.1 [韩国，大韩民国]", Some(None)),
            ("192.0.2.1 [虚构, 美国, 日本]", Some(Some("US"))),
            ("192.0.2.1 [中国, 香港]", Some(Some("HK"))),
            ("192.0.2.1 [AS00000, 澳门, 中国]", Some(Some("MO"))),
            ("2001:db8::1 [中国, 台湾省]", Some(Some("TW"))),
            ("192.0.2.1 [中国, 台湾]", Some(Some("TW"))),
            ("192.0.2.1 [中国, 虚构]", Some(Some("CN"))),
            ("192.0.2.1 [虚构网络]", Some(None)),
            ("[提示] 无归属\n192.0.2.1", None),
        ] {
            assert_eq!(parse_region(output), region, "{output}");
        }
    }

    async fn database() -> (tempfile::TempDir, Arc<Database>) {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Database::open(dir.path().join("test.db")).unwrap());
        db.migrate(vec![migrations::core()]).await.unwrap();
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO users (id, username, password_hash, role, agent_secret)
                 VALUES (1, 'test', 'unused', 'admin', 'example-secret');
                 INSERT INTO nodes (id, uuid, owner_id, name, region_manual)
                 VALUES (1, '00000000-0000-4000-8000-000000000001', 1, 'one', 'TW'),
                        (2, '00000000-0000-4000-8000-000000000002', 1, 'two', NULL);",
            )?;
            Ok(())
        })
        .await
        .unwrap();
        (dir, db)
    }

    async fn set_addr(db: &Database, id: i64, ip: &str) {
        node::update_public_ip(db, id, Some(ip.into()), None, false, 1)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn missing_nexttrace_warns_once_and_keeps_returning_error() {
        let (dir, db) = database().await;
        let missing = dir.path().join("missing-nexttrace");
        let warned = AtomicBool::new(false);
        let error = classify_spawn_error(&missing, io::ErrorKind::NotFound.into());
        assert!(should_warn(&error, &warned));
        assert!(!should_warn(&error, &warned));
        let other = classify_spawn_error(dir.path(), io::ErrorKind::NotFound.into());
        assert!(should_warn(&other, &warned));
        let permission = classify_spawn_error(&missing, io::ErrorKind::PermissionDenied.into());
        assert!(should_warn(&permission, &warned));

        let warned = AtomicBool::new(false);
        let query = |_| async {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                MissingNextTrace(io::ErrorKind::NotFound.into()),
            ))
        };
        for _ in 0..2 {
            assert_eq!(
                lookup(
                    &db,
                    1,
                    "192.0.2.1".parse().unwrap(),
                    LOOKUP_LIMIT,
                    &query,
                    &warned
                )
                .await,
                Err(RefreshError::Upstream)
            );
        }
        assert!(warned.load(Ordering::Relaxed));
    }

    async fn next_call(calls: &mut mpsc::UnboundedReceiver<IpAddr>) -> IpAddr {
        timeout(Duration::from_secs(5), calls.recv())
            .await
            .unwrap()
            .unwrap()
    }

    #[tokio::test]
    async fn automatic_queries_deduplicate_and_serialize_with_manual_refresh() {
        let (_dir, db) = database().await;
        let stop = CancellationToken::new();
        let permits = Arc::new(Semaphore::new(0));
        let (called, mut calls) = mpsc::unbounded_channel();
        let (service, worker) = GeoService::spawn_for_test(db.clone(), stop.clone(), {
            let permits = permits.clone();
            move |ip| {
                let called = called.clone();
                let permits = permits.clone();
                async move {
                    called.send(ip).unwrap();
                    permits.acquire().await.unwrap().forget();
                    Ok(format!("{ip} [中国, 香港]"))
                }
            }
        });
        let first = "192.0.2.1";
        let second = "192.0.2.2";
        let changed = "192.0.2.3";
        set_addr(&db, 1, first).await;
        service.report(1, first.parse().ok());
        assert_eq!(next_call(&mut calls).await.to_string(), first);
        for _ in 0..5 {
            service.report(1, first.parse().ok());
        }
        set_addr(&db, 2, second).await;
        let manual = tokio::spawn({
            let service = service.clone();
            async move { service.refresh(2).await }
        });
        timeout(Duration::from_secs(5), async {
            while !service.pending.lock().unwrap().contains_key(&2) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        set_addr(&db, 1, changed).await;
        service.report(1, changed.parse().ok());
        assert!(calls.try_recv().is_err());
        permits.add_permits(1);
        assert_eq!(next_call(&mut calls).await.to_string(), second);
        permits.add_permits(1);
        let refreshed = manual.await.unwrap().unwrap();
        assert_eq!(refreshed.region_detected, Some("HK"));
        assert_eq!(refreshed.region_ip.to_string(), second);
        assert_eq!(next_call(&mut calls).await.to_string(), changed);
        permits.add_permits(1);
        service.wait_idle(1).await;
        service.report(1, changed.parse().ok());
        service.wait_idle(1).await;
        assert!(calls.try_recv().is_err());
        let regions: (String, String) = db.read(|conn| {
            Ok(conn.query_row(
                "SELECT n.region_manual, g.region FROM nodes n JOIN node_geo g ON n.id = g.node_id WHERE n.id = 1",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        }).await.unwrap();
        assert_eq!(regions, ("TW".into(), "HK".into()));
        stop.cancel();
        worker.await.unwrap();

        let stop = CancellationToken::new();
        let (service, worker) = GeoService::spawn_for_test(db, stop.clone(), |_| async {
            panic!("已有同一 IP 的持久化结果");
        });
        service.report(1, changed.parse().ok());
        service.wait_idle(1).await;
        stop.cancel();
        worker.await.unwrap();
    }

    #[tokio::test]
    async fn timeout_preserves_result_and_identical_next_report_retries() {
        let (_dir, db) = database().await;
        let stop = CancellationToken::new();
        let (called, mut calls) = mpsc::unbounded_channel();
        let (service, worker) =
            GeoService::spawn(db.clone(), stop.clone(), Duration::from_millis(30), {
                let attempts = Mutex::new(0);
                move |ip| {
                    let attempt = {
                        let mut count = attempts.lock().unwrap();
                        *count += 1;
                        *count
                    };
                    called.send(ip).unwrap();
                    async move {
                        if attempt == 1 {
                            std::future::pending::<()>().await;
                        }
                        Ok(format!("{ip} [日本]"))
                    }
                }
            });
        let old: IpAddr = "192.0.2.1".parse().unwrap();
        let current: IpAddr = "192.0.2.2".parse().unwrap();
        set_addr(&db, 1, &current.to_string()).await;
        assert!(geo::save(
            &db,
            1,
            GeoResult {
                region_detected: Some("HK"),
                region_ip: old,
                region_checked_at: 1,
            }
        )
        .await
        .unwrap());
        assert_eq!(service.refresh(1).await, Err(RefreshError::Upstream));
        assert_eq!(next_call(&mut calls).await, current);
        assert_eq!(
            geo::target(&db, 1, None).await.unwrap().unwrap().saved_ip,
            Some(old)
        );
        service.report(1, Some(current));
        assert_eq!(next_call(&mut calls).await, current);
        service.wait_idle(1).await;
        assert_eq!(
            geo::target(&db, 1, None).await.unwrap().unwrap().saved_ip,
            Some(current)
        );
        stop.cancel();
        worker.await.unwrap();
    }
}
