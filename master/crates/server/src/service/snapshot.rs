use super::{
    account::{AuthUser, Clock},
    agent::{AgentHub, NodeLiveState},
    history_cache::SingleflightCache,
    http::{self, Precompressed},
};
use axum::{
    body::{Body, Bytes},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use pikalot_core::{
    snapshot::{
        self, AuthNodeRecord, AuthNodeScope, PublicNodeRecord, PublicSiteSettings,
        PublicSnapshotSource,
    },
    storage::{Database, Result as CoreResult},
};
use serde::{ser::SerializeTuple, Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    sync::{
        atomic::{AtomicI64, AtomicU64, Ordering},
        Arc, OnceLock, RwLock, Weak,
    },
    time::Duration,
};
use tokio::time::{interval_at, Instant, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

/// `live.json` 与 `/api/v1/live` 的固定列定义（`api.md` API01）。
pub(super) const LIVE_COLUMNS: [&str; 19] = [
    "id",
    "online",
    "last_active",
    "cpu",
    "mem_used",
    "swap_used",
    "disk_used",
    "net_up_speed",
    "net_down_speed",
    "net_up_total",
    "net_down_total",
    "uptime",
    "load1",
    "load5",
    "load15",
    "tcp_count",
    "udp_count",
    "process_count",
    "temperature",
];

/// 主控保留的最近公开 `meta` 版本数（`api.md` API02）。
pub(super) const MAX_META_VERSIONS: usize = 5;

/// 公开 1 天网络历史缓存有效期（60 秒，`api.md` API03、`data-delivery.md` §2.2）。
pub(super) const HISTORY_CACHE_TTL_MS: i64 = 60_000;

/// 历史缓存条目数量上界，防止内存无限增长。
pub(super) const MAX_HISTORY_CACHE_ENTRIES: usize = 1024;

/// 编译时嵌入内置默认主题清单（`api.md` API02、`.claude/p1-decisions.md` 第 25 条）。
const DEFAULT_THEME_MANIFEST_JSON: &str =
    include_str!("../../../../../web/src/themes/default/theme.json");

#[derive(Clone, Debug, Deserialize)]
struct BuiltInThemeManifest {
    id: String,
    name: String,
    version: String,
    #[serde(rename = "sdkVersion")]
    sdk_version: String,
}

fn builtin_theme() -> &'static BuiltInThemeManifest {
    static MANIFEST: OnceLock<BuiltInThemeManifest> = OnceLock::new();
    MANIFEST.get_or_init(|| {
        serde_json::from_str(DEFAULT_THEME_MANIFEST_JSON)
            .expect("内置默认主题 web/src/themes/default/theme.json 解析失败")
    })
}

/// 预序列化与预压缩的公开响应体，供公开端点直接协商返回。
#[derive(Clone, Debug)]
pub(super) struct EncodedBody {
    pub(super) plain: Bytes,
    pub(super) br: Bytes,
    pub(super) gzip: Bytes,
    pub(super) etag: HeaderValue,
    pub(super) hash: String,
}

impl EncodedBody {
    pub(super) fn from_json_bytes(plain: Vec<u8>) -> Self {
        let hash = sha256_prefix16(&plain);
        let etag = http::public_etag(&plain);
        let br = Bytes::from(compress_br(&plain));
        let gzip = Bytes::from(compress_gzip(&plain));
        Self {
            plain: Bytes::from(plain),
            br,
            gzip,
            etag,
            hash,
        }
    }
}

pub(super) fn sha256_prefix16(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let prefix = u64::from_be_bytes(digest[..8].try_into().unwrap());
    format!("{prefix:016x}")
}

fn compress_gzip(input: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(input).expect("写入内存 gzip 压缩器失败");
    encoder.finish().expect("结束内存 gzip 压缩器失败")
}

fn compress_br(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut writer = brotli::CompressorWriter::new(&mut out, 4096, 4, 22);
        writer.write_all(input).expect("写入内存 br 压缩器失败");
    }
    out
}

fn parse_quality(value: &str) -> Option<u16> {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let fraction = fraction
        .bytes()
        .zip([100, 10, 1])
        .map(|(byte, place)| u16::from(byte - b'0') * place)
        .sum();
    match whole {
        "0" => Some(fraction),
        "1" if fraction == 0 => Some(1000),
        _ => None,
    }
}

#[derive(Default)]
struct AcceptEncodings {
    br: Option<u16>,
    gzip: Option<u16>,
    identity: Option<u16>,
    wildcard: Option<u16>,
}

impl AcceptEncodings {
    fn from_headers(headers: &HeaderMap) -> Self {
        let mut result = Self::default();
        for line in headers
            .get_all(header::ACCEPT_ENCODING)
            .iter()
            .filter_map(|value| value.to_str().ok())
        {
            for entry in line.split(',') {
                let (coding, quality) = match entry.split_once(';') {
                    Some((coding, parameter)) => {
                        let quality = parameter
                            .split_once('=')
                            .filter(|(key, _)| key.trim().eq_ignore_ascii_case("q"))
                            .and_then(|(_, value)| parse_quality(value.trim()))
                            .unwrap_or(0);
                        (coding, quality)
                    }
                    None => (entry, 1000),
                };
                let preference = match coding.trim().to_ascii_lowercase().as_str() {
                    "br" => &mut result.br,
                    "gzip" => &mut result.gzip,
                    "identity" => &mut result.identity,
                    "*" => &mut result.wildcard,
                    _ => continue,
                };
                *preference = Some(preference.map_or(quality, |old| old.max(quality)));
            }
        }
        result
    }

    fn select(self) -> Option<Option<&'static str>> {
        let wildcard = self.wildcard.unwrap_or(0);
        let identity = self
            .identity
            .unwrap_or(if self.wildcard == Some(0) { 0 } else { 1 });
        let mut options = [
            (Some("br"), self.br.unwrap_or(wildcard)),
            (Some("gzip"), self.gzip.unwrap_or(wildcard)),
            (None, identity),
        ];
        options.sort_by_key(|(_, quality)| std::cmp::Reverse(*quality));
        options
            .into_iter()
            .find(|(_, quality)| *quality > 0)
            .map(|(encoding, _)| encoding)
    }
}

/// 按请求头 `If-None-Match` 与 `Accept-Encoding` 直接返回现成的预压缩字节。
pub(super) fn respond_encoded(
    headers: &HeaderMap,
    body: &EncodedBody,
    cache_control: HeaderValue,
) -> Response {
    if http::etag_matches(headers, &body.etag) {
        let mut response = StatusCode::NOT_MODIFIED.into_response();
        response
            .headers_mut()
            .insert(header::ETAG, body.etag.clone());
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, cache_control);
        response
            .headers_mut()
            .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
        response.extensions_mut().insert(Precompressed);
        return response;
    }

    let Some(encoding) = AcceptEncodings::from_headers(headers).select() else {
        let mut response = (
            StatusCode::NOT_ACCEPTABLE,
            [(header::VARY, "Accept-Encoding")],
        )
            .into_response();
        response.extensions_mut().insert(Precompressed);
        return response;
    };

    let payload = match encoding {
        Some("br") => body.br.clone(),
        Some("gzip") => body.gzip.clone(),
        None => body.plain.clone(),
        _ => unreachable!(),
    };
    let length = payload.len();
    let mut response = Response::new(Body::from(payload));
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, cache_control);
    response
        .headers_mut()
        .insert(header::ETAG, body.etag.clone());
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    response
        .headers_mut()
        .insert(header::CONTENT_LENGTH, length.into());
    if let Some(encoding) = encoding {
        response
            .headers_mut()
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static(encoding));
    }
    response.extensions_mut().insert(Precompressed);
    response
}

fn round2(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    let rounded = (value * 100.0).round() / 100.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

fn round2_opt(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite()).map(round2)
}

/// 列式实时节点行（19 列，与 `LIVE_COLUMNS` 顺序一致）。
#[derive(Clone, Debug, PartialEq)]
struct LiveRow {
    id: i64,
    online: u8,
    last_active: i64,
    cpu: f64,
    mem_used: u64,
    swap_used: u64,
    disk_used: u64,
    net_up_speed: f64,
    net_down_speed: f64,
    net_up_total: u64,
    net_down_total: u64,
    uptime: u64,
    load1: Option<f64>,
    load5: Option<f64>,
    load15: Option<f64>,
    tcp_count: Option<u64>,
    udp_count: Option<u64>,
    process_count: Option<u64>,
    temperature: Option<f64>,
}

impl LiveRow {
    fn from_state(node_id: i64, state: Option<&NodeLiveState>, now_ms: i64) -> Self {
        let online = u8::from(state.is_some_and(|s| s.is_public_online(now_ms)));
        let last_active = state.and_then(|s| s.last_seen_at).unwrap_or(0);
        if let Some(metrics) = state.and_then(|s| s.metrics.as_ref()) {
            Self {
                id: node_id,
                online,
                last_active,
                cpu: round2(metrics.cpu),
                mem_used: metrics.mem_used,
                swap_used: metrics.swap_used,
                disk_used: metrics.disk_used,
                net_up_speed: round2(metrics.net_up_speed),
                net_down_speed: round2(metrics.net_down_speed),
                net_up_total: metrics.net_up_total,
                net_down_total: metrics.net_down_total,
                uptime: metrics.uptime,
                load1: round2_opt(metrics.load1),
                load5: round2_opt(metrics.load5),
                load15: round2_opt(metrics.load15),
                tcp_count: metrics.tcp_count,
                udp_count: metrics.udp_count,
                process_count: metrics.process_count,
                temperature: round2_opt(metrics.temperature),
            }
        } else {
            Self {
                id: node_id,
                online,
                last_active,
                cpu: 0.0,
                mem_used: 0,
                swap_used: 0,
                disk_used: 0,
                net_up_speed: 0.0,
                net_down_speed: 0.0,
                net_up_total: 0,
                net_down_total: 0,
                uptime: 0,
                load1: None,
                load5: None,
                load15: None,
                tcp_count: None,
                udp_count: None,
                process_count: None,
                temperature: None,
            }
        }
    }
}

impl Serialize for LiveRow {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(19)?;
        tuple.serialize_element(&self.id)?;
        tuple.serialize_element(&self.online)?;
        tuple.serialize_element(&self.last_active)?;
        tuple.serialize_element(&self.cpu)?;
        tuple.serialize_element(&self.mem_used)?;
        tuple.serialize_element(&self.swap_used)?;
        tuple.serialize_element(&self.disk_used)?;
        tuple.serialize_element(&self.net_up_speed)?;
        tuple.serialize_element(&self.net_down_speed)?;
        tuple.serialize_element(&self.net_up_total)?;
        tuple.serialize_element(&self.net_down_total)?;
        tuple.serialize_element(&self.uptime)?;
        tuple.serialize_element(&self.load1)?;
        tuple.serialize_element(&self.load5)?;
        tuple.serialize_element(&self.load15)?;
        tuple.serialize_element(&self.tcp_count)?;
        tuple.serialize_element(&self.udp_count)?;
        tuple.serialize_element(&self.process_count)?;
        tuple.serialize_element(&self.temperature)?;
        tuple.end()
    }
}

// ---------- 公开数据类型（D03 严格独立，不从完整/认证对象过滤） ----------

#[derive(Serialize)]
struct PublicLivePayload {
    v: u32,
    seq: i64,
    at: i64,
    meta: String,
    online: u64,
    nodes: Vec<LiveRow>,
}

#[derive(Serialize)]
struct PublicSiteMeta {
    name: String,
    language: String,
    custom_code: String,
    resource_history: bool,
}

#[derive(Serialize)]
struct PublicMetaNode {
    id: i64,
    name: String,
    weight: i64,
    region: Option<String>,
    platform: Option<String>,
    arch: Option<String>,
    cpu_model: Option<String>,
    cpu_cores: Option<u32>,
    mem_total: Option<u64>,
    swap_total: Option<u64>,
    disk_total: Option<u64>,
    virtualization: Option<String>,
    boot_time: Option<u64>,
    public_note: String,
}

#[derive(Serialize)]
struct PublicThemeMeta {
    id: &'static str,
    name: &'static str,
    version: &'static str,
    sdk_version: &'static str,
    assets_base: Option<&'static str>,
    settings: serde_json::Map<String, serde_json::Value>,
    fallback_enabled: bool,
}

#[derive(Serialize)]
struct PublicMetaPayload {
    v: u32,
    site: PublicSiteMeta,
    poll_interval_secs: u64,
    columns: &'static [&'static str],
    nodes: Vec<PublicMetaNode>,
    theme: PublicThemeMeta,
    extensions: Vec<String>,
}

#[derive(Serialize)]
struct PublicHistoryService {
    id: i64,
    name: String,
}

#[derive(Serialize)]
struct PublicHistorySeries {
    service_id: i64,
    t: Vec<i64>,
    d: Vec<f64>,
}

#[derive(Serialize)]
struct PublicNetHistoryPayload {
    v: u32,
    node_id: i64,
    services: Vec<PublicHistoryService>,
    series: Vec<PublicHistorySeries>,
}

// ---------- 认证数据类型（API19、API20、API21） ----------

#[derive(Serialize)]
pub(super) struct AuthLivePayload {
    v: u32,
    seq: i64,
    at: i64,
    meta: String,
    online: u64,
    nodes: Vec<LiveRow>,
}

#[derive(Serialize)]
struct AuthSiteMeta {
    name: String,
    language: String,
    custom_code: String,
    resource_history: bool,
    dashboard_custom_code: String,
}

#[derive(Serialize)]
struct AuthMetaNode {
    id: i64,
    name: String,
    weight: i64,
    region: Option<String>,
    platform: Option<String>,
    arch: Option<String>,
    cpu_model: Option<String>,
    cpu_cores: Option<u32>,
    mem_total: Option<u64>,
    swap_total: Option<u64>,
    disk_total: Option<u64>,
    virtualization: Option<String>,
    boot_time: Option<u64>,
    public_note: String,
    agent_version: Option<String>,
    platform_version: Option<String>,
}

#[derive(Serialize)]
struct AuthThemeMeta {
    id: &'static str,
    name: &'static str,
    version: &'static str,
    sdk_version: &'static str,
    assets_base: Option<&'static str>,
    settings: serde_json::Map<String, serde_json::Value>,
    fallback_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    load_error: Option<Option<String>>,
}

#[derive(Serialize)]
struct AuthMetaBody {
    v: u32,
    panel_version: &'static str,
    site: AuthSiteMeta,
    poll_interval_secs: u64,
    columns: &'static [&'static str],
    nodes: Vec<AuthMetaNode>,
    theme: AuthThemeMeta,
    extensions: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct AuthMetaPayload {
    hash: String,
    #[serde(flatten)]
    body: AuthMetaBody,
}

#[derive(Clone, Serialize)]
pub(super) struct AuthHistoryService {
    id: i64,
    name: String,
}

#[derive(Clone, Serialize)]
pub(super) struct AuthHistorySeries {
    service_id: i64,
    t: Vec<i64>,
    d: Vec<f64>,
}

#[derive(Clone, Serialize)]
pub(super) struct AuthNetHistoryPayload {
    v: u32,
    node_id: i64,
    services: Vec<AuthHistoryService>,
    series: Vec<AuthHistorySeries>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum HistoryRange {
    Day1,
    Day7,
    Day30,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct AuthNetCacheKey {
    node_id: i64,
    range: HistoryRange,
    include_hidden_services: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HistoryLoadError {
    NotFound,
    Internal,
}

#[derive(Clone)]
struct CachedMeta {
    hash: String,
    body: Arc<EncodedBody>,
    node_ids: HashSet<i64>,
}

/// 内存中原子替换的公开快照（`live` + 最近 5 版 `meta`）。
pub(super) struct PublicSnapshot {
    pub(super) live: Arc<EncodedBody>,
    pub(super) current_meta_hash: String,
    metas: Vec<CachedMeta>,
    public_node_ids: HashSet<i64>,
}

impl PublicSnapshot {
    pub(super) fn find_meta(&self, hash: &str) -> Option<&Arc<EncodedBody>> {
        self.metas
            .iter()
            .rev()
            .find(|entry| entry.hash == hash)
            .map(|entry| &entry.body)
    }
}

struct SnapshotStoreInner {
    database: Arc<Database>,
    agent_hub: AgentHub,
    poll_interval_secs: u64,
    live_cache_control: HeaderValue,
    clock: Clock,
    last_seq: AtomicI64,
    generation_count: AtomicU64,
    public: RwLock<Arc<PublicSnapshot>>,
    public_net_cache: SingleflightCache<i64, Arc<EncodedBody>, HistoryLoadError>,
    auth_net_cache:
        SingleflightCache<AuthNetCacheKey, Arc<AuthNetHistoryPayload>, HistoryLoadError>,
}

/// 供节点删除路径驱逐历史缓存的弱引用句柄，避免与 `AgentHub` 形成循环引用。
#[derive(Clone)]
pub(super) struct HistoryCacheEvictor {
    inner: Weak<SnapshotStoreInner>,
}

impl HistoryCacheEvictor {
    pub(super) fn evict_node(&self, node_id: i64) {
        if let Some(inner) = self.inner.upgrade() {
            SnapshotStore { inner }.evict_node_history(node_id);
        }
    }
}

/// 主控快照与历史缓存服务（D01–D04）。
#[derive(Clone)]
pub(super) struct SnapshotStore {
    inner: Arc<SnapshotStoreInner>,
}

impl SnapshotStore {
    pub(super) fn new(
        database: Arc<Database>,
        agent_hub: AgentHub,
        poll_interval_secs: u64,
    ) -> Self {
        Self::with_clock(
            database,
            agent_hub,
            poll_interval_secs,
            Arc::new(|| chrono::Utc::now().timestamp_millis()),
        )
    }

    pub(super) fn with_clock(
        database: Arc<Database>,
        agent_hub: AgentHub,
        poll_interval_secs: u64,
        clock: Clock,
    ) -> Self {
        let initial = build_empty_public_snapshot(poll_interval_secs, (clock)());
        let live_cache_control =
            HeaderValue::from_str(&format!("public, max-age=0, s-maxage={poll_interval_secs}"))
                .expect("Cache-Control 仅含 ASCII 字符");
        let public_net_cache = SingleflightCache::new(
            HISTORY_CACHE_TTL_MS,
            MAX_HISTORY_CACHE_ENTRIES,
            Arc::clone(&clock),
        );
        let auth_net_cache = SingleflightCache::new(
            HISTORY_CACHE_TTL_MS,
            MAX_HISTORY_CACHE_ENTRIES,
            Arc::clone(&clock),
        );
        Self {
            inner: Arc::new(SnapshotStoreInner {
                database,
                agent_hub,
                poll_interval_secs,
                live_cache_control,
                clock,
                last_seq: AtomicI64::new(0),
                generation_count: AtomicU64::new(0),
                public: RwLock::new(Arc::new(initial)),
                public_net_cache,
                auth_net_cache,
            }),
        }
    }

    pub(super) fn history_evictor(&self) -> HistoryCacheEvictor {
        HistoryCacheEvictor {
            inner: Arc::downgrade(&self.inner),
        }
    }

    pub(super) fn live_cache_control(&self) -> HeaderValue {
        self.inner.live_cache_control.clone()
    }

    pub(super) fn public_snapshot(&self) -> Arc<PublicSnapshot> {
        Arc::clone(&self.inner.public.read().unwrap())
    }

    /// 进程内严格递增的 UTC 毫秒序列号：`max(当前 UTC 毫秒, 上一值 + 1)`，不持久化。
    pub(super) fn next_seq(&self) -> i64 {
        let now = (self.inner.clock)();
        let mut current = self.inner.last_seq.load(Ordering::Relaxed);
        loop {
            let next = if current == 0 {
                now
            } else {
                now.max(current.saturating_add(1))
            };
            match self.inner.last_seq.compare_exchange_weak(
                current,
                next,
                Ordering::SeqCst,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    /// 驱逐指定节点的公开与认证历史缓存条目（含在途加载）。
    pub(super) fn evict_node_history(&self, node_id: i64) {
        self.inner.public_net_cache.evict_where(|&id| id == node_id);
        self.inner
            .auth_net_cache
            .evict_where(|key| key.node_id == node_id);
    }

    /// 执行一次公开快照生成：从只读库取公开静态资料与设置，结合内存实时指标，
    /// 序列化一次、br 与 gzip 各压缩一次并原子替换。
    pub(super) async fn refresh_once(&self) -> CoreResult<()> {
        let source = snapshot::load_public_snapshot_source(&self.inner.database).await?;
        let states = self.inner.agent_hub.snapshot_states();
        let state_map: HashMap<i64, NodeLiveState> = states
            .into_iter()
            .map(|state| (state.node_id, state))
            .collect();

        let now_ms = (self.inner.clock)();
        let seq = self.next_seq();
        let meta_payload = build_public_meta(&source, self.inner.poll_interval_secs);
        let meta_plain = serde_json::to_vec(&meta_payload)?;
        let meta_hash = sha256_prefix16(&meta_plain);
        let new_public_ids: HashSet<i64> = source.nodes.iter().map(|node| node.id).collect();

        let previous = self.public_snapshot();
        let mut metas = previous.metas.clone();
        // 节点被隐藏或删除时，包含该节点的所有旧版公开 meta 一并淘汰；不含它的旧版照常保留。
        metas.retain(|entry| entry.node_ids.is_subset(&new_public_ids));
        if previous.current_meta_hash != meta_hash
            || !metas.iter().any(|entry| entry.hash == meta_hash)
        {
            let encoded_meta = Arc::new(EncodedBody::from_json_bytes(meta_plain));
            metas.retain(|entry| entry.hash != meta_hash);
            metas.push(CachedMeta {
                hash: meta_hash.clone(),
                body: encoded_meta,
                node_ids: new_public_ids.clone(),
            });
            if metas.len() > MAX_META_VERSIONS {
                let overflow = metas.len() - MAX_META_VERSIONS;
                metas.drain(0..overflow);
            }
        }

        let live_nodes: Vec<LiveRow> = source
            .nodes
            .iter()
            .map(|node| LiveRow::from_state(node.id, state_map.get(&node.id), now_ms))
            .collect();
        let live_payload = PublicLivePayload {
            v: 1,
            seq,
            at: now_ms,
            meta: meta_hash.clone(),
            online: 0,
            nodes: live_nodes,
        };
        let live_plain = serde_json::to_vec(&live_payload)?;
        let encoded_live = Arc::new(EncodedBody::from_json_bytes(live_plain));

        let removed_from_public: Vec<i64> = previous
            .public_node_ids
            .difference(&new_public_ids)
            .copied()
            .collect();

        let next = Arc::new(PublicSnapshot {
            live: encoded_live,
            current_meta_hash: meta_hash,
            metas,
            public_node_ids: new_public_ids,
        });
        {
            let mut guard = self.inner.public.write().unwrap();
            *guard = next;
        }
        self.inner.generation_count.fetch_add(1, Ordering::Relaxed);

        for node_id in removed_from_public {
            self.evict_node_history(node_id);
        }
        Ok(())
    }

    /// 后台周期快照生成循环（单一任务）。
    pub(super) async fn run_loop(self, stop: CancellationToken) {
        let period = Duration::from_secs(self.inner.poll_interval_secs);
        let mut ticker = interval_at(Instant::now() + period, period);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                _ = ticker.tick() => {
                    if let Err(error) = self.refresh_once().await {
                        tracing::error!(%error, "生成公开快照失败");
                    }
                }
            }
        }
    }

    /// API03 公开 1 天网络历史（带 60 秒过期缓存与并发合并）。
    pub(super) async fn get_public_net_1d(
        &self,
        node_id: i64,
    ) -> Result<Arc<EncodedBody>, HistoryLoadError> {
        let database = Arc::clone(&self.inner.database);
        self.inner
            .public_net_cache
            .get_or_load(
                node_id,
                move || async move {
                    let visible =
                        snapshot::is_public_node(&database, node_id)
                            .await
                            .map_err(|error| {
                                tracing::error!(node_id, %error, "查询公开节点可见性失败");
                                HistoryLoadError::Internal
                            })?;
                    if !visible {
                        return Err(HistoryLoadError::NotFound);
                    }
                    let payload = PublicNetHistoryPayload {
                        v: 1,
                        node_id,
                        services: Vec::new(),
                        series: Vec::new(),
                    };
                    let bytes = serde_json::to_vec(&payload).map_err(|error| {
                        tracing::error!(node_id, %error, "序列化公开网络历史失败");
                        HistoryLoadError::Internal
                    })?;
                    Ok(Arc::new(EncodedBody::from_json_bytes(bytes)))
                },
                || HistoryLoadError::Internal,
            )
            .await
    }

    /// API19 认证实时快照。
    pub(super) async fn build_auth_live(&self, auth: &AuthUser) -> CoreResult<AuthLivePayload> {
        let scope = auth_scope(auth);
        let source = snapshot::load_auth_snapshot_source(&self.inner.database, scope).await?;
        let meta =
            build_auth_meta_payload(&source, self.inner.poll_interval_secs, auth.is_admin())?;
        let states = self.inner.agent_hub.snapshot_states();
        let state_map: HashMap<i64, NodeLiveState> = states
            .into_iter()
            .map(|state| (state.node_id, state))
            .collect();
        let now_ms = (self.inner.clock)();
        let seq = self.next_seq();
        let nodes = source
            .nodes
            .iter()
            .map(|node| LiveRow::from_state(node.id, state_map.get(&node.id), now_ms))
            .collect();
        Ok(AuthLivePayload {
            v: 1,
            seq,
            at: now_ms,
            meta: meta.hash,
            online: 0,
            nodes,
        })
    }

    /// API20 认证元数据。
    pub(super) async fn build_auth_meta(&self, auth: &AuthUser) -> CoreResult<AuthMetaPayload> {
        let scope = auth_scope(auth);
        let source = snapshot::load_auth_snapshot_source(&self.inner.database, scope).await?;
        build_auth_meta_payload(&source, self.inner.poll_interval_secs, auth.is_admin())
    }

    /// API21 认证网络历史（同键并发合并）。
    pub(super) async fn get_auth_net(
        &self,
        node_id: i64,
        range: HistoryRange,
        include_hidden_services: bool,
    ) -> Result<Arc<AuthNetHistoryPayload>, HistoryLoadError> {
        let key = AuthNetCacheKey {
            node_id,
            range,
            include_hidden_services,
        };
        self.inner
            .auth_net_cache
            .get_or_load(
                key,
                move || async move {
                    Ok(Arc::new(AuthNetHistoryPayload {
                        v: 1,
                        node_id,
                        services: Vec::new(),
                        series: Vec::new(),
                    }))
                },
                || HistoryLoadError::Internal,
            )
            .await
    }

    pub(super) fn database(&self) -> &Database {
        &self.inner.database
    }

    #[cfg(test)]
    pub(super) fn generation_count(&self) -> u64 {
        self.inner.generation_count.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    pub(super) fn public_net_cache_len(&self) -> usize {
        self.inner.public_net_cache.len()
    }

    #[cfg(test)]
    pub(super) fn auth_net_cache_len(&self) -> usize {
        self.inner.auth_net_cache.len()
    }
}

fn auth_scope(auth: &AuthUser) -> AuthNodeScope {
    if auth.is_admin() {
        AuthNodeScope::All
    } else {
        AuthNodeScope::GuestAndOwner(auth.user().id)
    }
}

fn build_empty_public_snapshot(poll_interval_secs: u64, now_ms: i64) -> PublicSnapshot {
    let source = PublicSnapshotSource {
        site: PublicSiteSettings {
            site_name: String::new(),
            language: "zh-CN".into(),
            custom_code: String::new(),
            theme_fallback_enabled: false,
        },
        nodes: Vec::new(),
    };
    let meta_payload = build_public_meta(&source, poll_interval_secs);
    let meta_plain = serde_json::to_vec(&meta_payload).expect("序列化初始公开元数据失败");
    let encoded_meta = Arc::new(EncodedBody::from_json_bytes(meta_plain));
    let meta_hash = encoded_meta.hash.clone();
    let live_payload = PublicLivePayload {
        v: 1,
        seq: now_ms,
        at: now_ms,
        meta: meta_hash.clone(),
        online: 0,
        nodes: Vec::new(),
    };
    let live_plain = serde_json::to_vec(&live_payload).expect("序列化初始公开实时快照失败");
    let encoded_live = Arc::new(EncodedBody::from_json_bytes(live_plain));
    PublicSnapshot {
        live: encoded_live,
        current_meta_hash: String::new(),
        metas: Vec::new(),
        public_node_ids: HashSet::new(),
    }
}

fn build_public_meta(source: &PublicSnapshotSource, poll_interval_secs: u64) -> PublicMetaPayload {
    let theme = builtin_theme();
    PublicMetaPayload {
        v: 1,
        site: PublicSiteMeta {
            name: source.site.site_name.clone(),
            language: source.site.language.clone(),
            custom_code: source.site.custom_code.clone(),
            resource_history: false,
        },
        poll_interval_secs,
        columns: &LIVE_COLUMNS,
        nodes: source.nodes.iter().map(public_meta_node).collect(),
        theme: PublicThemeMeta {
            id: &theme.id,
            name: &theme.name,
            version: &theme.version,
            sdk_version: &theme.sdk_version,
            assets_base: None,
            settings: serde_json::Map::new(),
            fallback_enabled: source.site.theme_fallback_enabled,
        },
        extensions: Vec::new(),
    }
}

fn public_meta_node(node: &PublicNodeRecord) -> PublicMetaNode {
    PublicMetaNode {
        id: node.id,
        name: node.name.clone(),
        weight: node.weight,
        region: node.region.clone(),
        platform: node.host.platform.clone(),
        arch: node.host.arch.clone(),
        cpu_model: node.host.cpu_model.clone(),
        cpu_cores: node.host.cpu_cores,
        mem_total: node.host.mem_total,
        swap_total: node.host.swap_total,
        disk_total: node.host.disk_total,
        virtualization: node.host.virtualization.clone(),
        boot_time: node.host.boot_time,
        public_note: node.public_note.clone(),
    }
}

fn build_auth_meta_payload(
    source: &snapshot::AuthSnapshotSource,
    poll_interval_secs: u64,
    is_admin: bool,
) -> CoreResult<AuthMetaPayload> {
    let theme = builtin_theme();
    let body = AuthMetaBody {
        v: 1,
        panel_version: crate::PANEL_VERSION,
        site: AuthSiteMeta {
            name: source.site.site_name.clone(),
            language: source.site.language.clone(),
            custom_code: source.site.custom_code.clone(),
            resource_history: false,
            dashboard_custom_code: source.site.dashboard_custom_code.clone(),
        },
        poll_interval_secs,
        columns: &LIVE_COLUMNS,
        nodes: source.nodes.iter().map(auth_meta_node).collect(),
        theme: AuthThemeMeta {
            id: &theme.id,
            name: &theme.name,
            version: &theme.version,
            sdk_version: &theme.sdk_version,
            assets_base: None,
            settings: serde_json::Map::new(),
            fallback_enabled: source.site.theme_fallback_enabled,
            load_error: is_admin.then_some(None),
        },
        extensions: Vec::new(),
    };
    let bytes = serde_json::to_vec(&body)?;
    let hash = sha256_prefix16(&bytes);
    Ok(AuthMetaPayload { hash, body })
}

fn auth_meta_node(node: &AuthNodeRecord) -> AuthMetaNode {
    AuthMetaNode {
        id: node.id,
        name: node.name.clone(),
        weight: node.weight,
        region: node.region.clone(),
        platform: node.host.platform.clone(),
        arch: node.host.arch.clone(),
        cpu_model: node.host.cpu_model.clone(),
        cpu_cores: node.host.cpu_cores,
        mem_total: node.host.mem_total,
        swap_total: node.host.swap_total,
        disk_total: node.host.disk_total,
        virtualization: node.host.virtualization.clone(),
        boot_time: node.host.boot_time,
        public_note: node.public_note.clone(),
        agent_version: node.agent_version.clone(),
        platform_version: node.host.platform_version.clone(),
    }
}
