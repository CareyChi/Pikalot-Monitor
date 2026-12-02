use super::{
    agent::AgentHub,
    outbound::{Outbound, OutboundError},
};
use chrono::{Local, SecondsFormat, TimeZone};
use pikalot_core::{
    node::{NodeMetrics, StoredHostInfo},
    notification::{self, NotificationConfig, NotificationError},
    storage::{Database, Result as StorageResult},
};
use reqwest::{
    header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE},
    Method, Request, Url,
};
use rusqlite::OptionalExtension;
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    sync::Arc,
};
use tokio::{
    sync::{mpsc, Semaphore},
    task::{JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

const QUEUE_CAPACITY: usize = 256;
const SEND_CONCURRENCY: usize = 8;
const REQUEST_LIMIT: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub(super) struct NodeContext {
    pub id: i64,
    pub name: String,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    pub host: Option<StoredHostInfo>,
    pub metrics: Option<NodeMetrics>,
}

#[derive(Clone, Debug)]
pub(super) enum MonitorState {
    Healthy,
    LowAvailability,
    Failed,
}

#[derive(Clone, Debug)]
pub(super) enum LatencyDirection {
    AboveMaximum,
    BelowMinimum,
}

#[derive(Clone, Debug)]
pub(super) enum MessageBody {
    Test,
    Alert {
        node: String,
        rule: String,
        recovered: bool,
    },
    Monitor {
        service: String,
        node: String,
        state: MonitorState,
        availability: f64,
        error: Option<String>,
    },
    Latency {
        service: String,
        node: String,
        value: f64,
        threshold: f64,
        direction: LatencyDirection,
    },
    CertificateExpiry {
        service: String,
        node: String,
        not_after: i64,
    },
    CertificateChange {
        service: String,
        node: String,
        old_issuer: String,
        issuer: String,
        old_not_after: i64,
        not_after: i64,
    },
    Task {
        task: String,
        node: String,
        success: bool,
        output: String,
        error: Option<String>,
    },
    IpChange {
        node: String,
        old: String,
        new: String,
    },
}

#[derive(Clone, Debug)]
pub(super) struct Message {
    pub body: MessageBody,
    pub node: Option<NodeContext>,
}

fn append_line(text: &mut String, line: &str) {
    if !line.is_empty() {
        text.push('\n');
        text.push_str(line);
    }
}

fn datetime(seconds: i64) -> String {
    Local
        .timestamp_opt(seconds, 0)
        .single()
        .map(|time| time.to_rfc3339_opts(SecondsFormat::Secs, false))
        .unwrap_or_default()
}

impl MessageBody {
    fn render(&self, language: &str) -> String {
        let english = language == "en";
        match self {
            Self::Test => if english {
                "[Pikalot] Test message"
            } else {
                "[Pikalot] 测试消息"
            }
            .into(),
            Self::Alert {
                node,
                rule,
                recovered,
            } => match (english, recovered) {
                (true, false) => format!("[Alert] Node \"{node}\" triggered rule \"{rule}\""),
                (true, true) => {
                    format!("[Recovery] Node \"{node}\" recovered from rule \"{rule}\"")
                }
                (false, false) => format!("[警报] 节点“{node}”触发规则“{rule}”"),
                (false, true) => format!("[恢复] 节点“{node}”已从规则“{rule}”恢复"),
            },
            Self::Monitor {
                service,
                node,
                state,
                availability,
                error,
            } => {
                let state = match (english, state) {
                    (true, MonitorState::Healthy) => "healthy",
                    (true, MonitorState::LowAvailability) => "low availability",
                    (true, MonitorState::Failed) => "failed",
                    (false, MonitorState::Healthy) => "正常",
                    (false, MonitorState::LowAvailability) => "可用率低",
                    (false, MonitorState::Failed) => "故障",
                };
                let mut text = if english {
                    format!("[Monitor] Service \"{service}\" is {state}, availability {availability:.2}% (node \"{node}\")")
                } else {
                    format!("[监测] 服务“{service}”状态变为{state}，可用率 {availability:.2}%（节点“{node}”）")
                };
                if let Some(error) = error {
                    append_line(&mut text, error);
                }
                text
            }
            Self::Latency {
                service,
                node,
                value,
                threshold,
                direction,
            } => {
                let direction = match (english, direction) {
                    (true, LatencyDirection::AboveMaximum) => "above maximum",
                    (true, LatencyDirection::BelowMinimum) => "below minimum",
                    (false, LatencyDirection::AboveMaximum) => "高于最大值",
                    (false, LatencyDirection::BelowMinimum) => "低于最小值",
                };
                if english {
                    format!("[Latency] Service \"{service}\" on node \"{node}\": {value} ms, {direction} {threshold} ms")
                } else {
                    format!("[延迟] 服务“{service}”在节点“{node}”的延迟 {value} ms，{direction} {threshold} ms")
                }
            }
            Self::CertificateExpiry {
                service,
                node,
                not_after,
            } => {
                let time = datetime(*not_after);
                if english {
                    format!(
                        "[Certificate] Service \"{service}\" expires at {time} (node \"{node}\")"
                    )
                } else {
                    format!("[证书] 服务“{service}”的证书将于 {time} 到期（节点“{node}”）")
                }
            }
            Self::CertificateChange {
                service,
                node,
                old_issuer,
                issuer,
                old_not_after,
                not_after,
            } => {
                let old = datetime(*old_not_after);
                let new = datetime(*not_after);
                if english {
                    format!("[Certificate] Service \"{service}\" changed (node \"{node}\"): issuer {old_issuer} → {issuer}, expiry {old} → {new}")
                } else {
                    format!("[证书] 服务“{service}”的证书已变化（节点“{node}”）：颁发者 {old_issuer} → {issuer}，到期时间 {old} → {new}")
                }
            }
            Self::Task {
                task,
                node,
                success,
                output,
                error,
            } => {
                let mut text = if english {
                    format!(
                        "[Task] \"{task}\" on node \"{node}\" {}",
                        if *success { "succeeded" } else { "failed" }
                    )
                } else {
                    format!(
                        "[任务] “{task}”在节点“{node}”执行{}",
                        if *success { "成功" } else { "失败" }
                    )
                };
                append_line(&mut text, output);
                if let Some(error) = error {
                    append_line(&mut text, error);
                }
                text
            }
            Self::IpChange { node, old, new } => {
                if english {
                    format!("[IP] Node \"{node}\" public address changed: {old} → {new}")
                } else {
                    format!("[IP] 节点“{node}”的公网地址已变化：{old} → {new}")
                }
            }
        }
    }
}

type Variables = BTreeMap<&'static str, String>;

const NODE_VARIABLES: [&str; 23] = [
    "SERVER.NAME",
    "SERVER.ID",
    "SERVER.IP",
    "SERVER.IPV4",
    "SERVER.IPV6",
    "SERVER.CPUUSED",
    "SERVER.MEMUSED",
    "SERVER.SWAPUSED",
    "SERVER.DISKUSED",
    "SERVER.MEMTOTAL",
    "SERVER.SWAPTOTAL",
    "SERVER.DISKTOTAL",
    "SERVER.NETINSPEED",
    "SERVER.NETOUTSPEED",
    "SERVER.NETINTRANSFER",
    "SERVER.NETOUTTRANSFER",
    "SERVER.LOAD1",
    "SERVER.LOAD5",
    "SERVER.LOAD15",
    "SERVER.TCPCONNCOUNT",
    "SERVER.UDPCONNCOUNT",
    "PIKALOT",
    "DATETIME",
];

fn bytes(value: f64) -> String {
    let mut value = value;
    let units = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut index = 0;
    while value >= 1024.0 && index < units.len() - 1 {
        value /= 1024.0;
        index += 1;
    }
    format!("{value:.2} {}", units[index])
}

fn variables(message: &Message, language: &str, units: bool, now: i64) -> Variables {
    let mut vars: Variables = NODE_VARIABLES
        .into_iter()
        .map(|key| (key, String::new()))
        .collect();
    vars.insert("PIKALOT", message.body.render(language));
    vars.insert("DATETIME", datetime(now / 1000));
    let Some(node) = &message.node else {
        return vars;
    };
    vars.insert("SERVER.ID", node.id.to_string());
    vars.insert("SERVER.NAME", node.name.clone());
    vars.insert("SERVER.IPV4", node.ipv4.clone().unwrap_or_default());
    vars.insert("SERVER.IPV6", node.ipv6.clone().unwrap_or_default());
    vars.insert(
        "SERVER.IP",
        node.ipv4
            .iter()
            .chain(node.ipv6.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join(" "),
    );
    if let Some(host) = &node.host {
        for (key, total) in [
            ("SERVER.MEMTOTAL", host.mem_total),
            ("SERVER.SWAPTOTAL", host.swap_total),
            ("SERVER.DISKTOTAL", host.disk_total),
        ] {
            vars.insert(
                key,
                if units {
                    bytes(total as f64)
                } else {
                    total.to_string()
                },
            );
        }
    }
    let Some(metrics) = &node.metrics else {
        return vars;
    };
    vars.insert(
        "SERVER.CPUUSED",
        if units {
            format!("{:.2}%", metrics.cpu)
        } else {
            metrics.cpu.to_string()
        },
    );
    for (key, value, total) in [
        (
            "SERVER.MEMUSED",
            metrics.mem_used,
            node.host.as_ref().map(|host| host.mem_total),
        ),
        (
            "SERVER.SWAPUSED",
            metrics.swap_used,
            node.host.as_ref().map(|host| host.swap_total),
        ),
        (
            "SERVER.DISKUSED",
            metrics.disk_used,
            node.host.as_ref().map(|host| host.disk_total),
        ),
    ] {
        vars.insert(
            key,
            if units {
                total
                    .filter(|total| *total > 0)
                    .map(|total| format!("{:.2}%", value as f64 * 100.0 / total as f64))
                    .unwrap_or_default()
            } else {
                value.to_string()
            },
        );
    }
    for (key, value) in [
        ("SERVER.NETINSPEED", metrics.net_down_speed),
        ("SERVER.NETOUTSPEED", metrics.net_up_speed),
    ] {
        vars.insert(
            key,
            if units {
                format!("{}/s", bytes(value))
            } else {
                value.to_string()
            },
        );
    }
    for (key, value) in [
        ("SERVER.NETINTRANSFER", metrics.net_down_total),
        ("SERVER.NETOUTTRANSFER", metrics.net_up_total),
    ] {
        vars.insert(
            key,
            if units {
                bytes(value as f64)
            } else {
                value.to_string()
            },
        );
    }
    for (key, value) in [
        ("SERVER.LOAD1", metrics.load1),
        ("SERVER.LOAD5", metrics.load5),
        ("SERVER.LOAD15", metrics.load15),
    ] {
        vars.insert(
            key,
            value.map(|value| value.to_string()).unwrap_or_default(),
        );
    }
    vars.insert(
        "SERVER.TCPCONNCOUNT",
        metrics
            .tcp_count
            .map(|value| value.to_string())
            .unwrap_or_default(),
    );
    vars.insert(
        "SERVER.UDPCONNCOUNT",
        metrics
            .udp_count
            .map(|value| value.to_string())
            .unwrap_or_default(),
    );
    vars
}

#[derive(Clone, Copy)]
enum Encoding {
    Raw,
    Url,
    Form,
}

fn append(
    output: &mut Vec<u8>,
    remaining: &mut usize,
    value: &[u8],
    encoding: Encoding,
) -> Result<(), &'static str> {
    let plain =
        |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
    let length = match encoding {
        Encoding::Raw => value.len(),
        _ => value.iter().try_fold(0_usize, |length, &byte| {
            let width = if plain(byte) || (byte == b' ' && matches!(encoding, Encoding::Form)) {
                1
            } else {
                3
            };
            let next = length + width;
            (next <= *remaining).then_some(next).ok_or("request_size")
        })?,
    };
    if length > *remaining {
        return Err("request_size");
    }
    *remaining -= length;
    if matches!(encoding, Encoding::Raw) {
        output.extend_from_slice(value);
    } else {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        for &byte in value {
            if plain(byte) {
                output.push(byte);
            } else if byte == b' ' && matches!(encoding, Encoding::Form) {
                output.push(b'+');
            } else {
                output.extend_from_slice(&[
                    b'%',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 15) as usize],
                ]);
            }
        }
    }
    Ok(())
}

fn expand(
    template: &str,
    vars: &Variables,
    mut write: impl FnMut(&str, bool) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let mut rest = template;
    while let Some(start) = rest.find('#') {
        write(&rest[..start], false)?;
        let Some(end) = rest[start + 1..].find('#').map(|end| start + 1 + end) else {
            write(&rest[start..], false)?;
            return Ok(());
        };
        if let Some(value) = vars.get(&rest[start + 1..end]) {
            write(value, true)?;
        } else {
            write(&rest[start..=end], false)?;
        }
        rest = &rest[end + 1..];
    }
    write(rest, false)
}

fn replace(
    template: &str,
    vars: &Variables,
    url: bool,
    limit: usize,
) -> Result<String, &'static str> {
    let mut output = Vec::new();
    let mut remaining = limit;
    expand(template, vars, |value, variable| {
        append(
            &mut output,
            &mut remaining,
            value.as_bytes(),
            if url && variable {
                Encoding::Url
            } else {
                Encoding::Raw
            },
        )
    })?;
    Ok(String::from_utf8(output).unwrap())
}

struct JsonWriter<'a> {
    output: &'a mut Vec<u8>,
    remaining: &'a mut usize,
    encoding: Encoding,
}

impl Write for JsonWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        append(self.output, self.remaining, bytes, self.encoding)
            .map_err(|_| io::Error::new(io::ErrorKind::FileTooLarge, "request_size"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn json_string(
    value: &str,
    vars: &Variables,
    output: &mut Vec<u8>,
    remaining: &mut usize,
    encoding: Encoding,
) -> Result<(), &'static str> {
    let value = replace(value, vars, false, *remaining)?;
    serde_json::to_writer(
        JsonWriter {
            output,
            remaining,
            encoding,
        },
        &value,
    )
    .map_err(|_| "request_size")
}

fn json_value(
    value: &Value,
    vars: &Variables,
    output: &mut Vec<u8>,
    remaining: &mut usize,
    encoding: Encoding,
) -> Result<(), &'static str> {
    match value {
        Value::String(value) => json_string(value, vars, output, remaining, encoding),
        Value::Array(values) => {
            append(output, remaining, b"[", encoding)?;
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    append(output, remaining, b",", encoding)?;
                }
                json_value(value, vars, output, remaining, encoding)?;
            }
            append(output, remaining, b"]", encoding)
        }
        Value::Object(values) => {
            append(output, remaining, b"{", encoding)?;
            for (index, (key, value)) in values.iter().enumerate() {
                if index > 0 {
                    append(output, remaining, b",", encoding)?;
                }
                json_string(key, vars, output, remaining, encoding)?;
                append(output, remaining, b":", encoding)?;
                json_value(value, vars, output, remaining, encoding)?;
            }
            append(output, remaining, b"}", encoding)
        }
        value => serde_json::to_writer(
            JsonWriter {
                output,
                remaining,
                encoding,
            },
            value,
        )
        .map_err(|_| "request_size"),
    }
}

fn header(
    headers: &mut HeaderMap,
    remaining: &mut usize,
    name: HeaderName,
    value: HeaderValue,
) -> Result<(), &'static str> {
    if let Some(previous) = headers.remove(&name) {
        *remaining += name.as_str().len() + previous.as_bytes().len();
    }
    let length = name.as_str().len() + value.as_bytes().len();
    if length > *remaining {
        return Err("request_size");
    }
    *remaining -= length;
    headers.insert(name, value);
    Ok(())
}

pub(super) fn request(
    config: &NotificationConfig,
    vars: &Variables,
) -> Result<Request, &'static str> {
    let url = Url::parse(&replace(&config.url, vars, true, REQUEST_LIMIT)?).map_err(|_| "url")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("url");
    }
    let mut remaining = REQUEST_LIMIT
        .checked_sub(url.as_str().len())
        .ok_or("request_size")?;
    let method: Method = config.method.parse().map_err(|_| "method")?;
    let mut request = Request::new(method.clone(), url);
    let values: BTreeMap<String, String> =
        serde_json::from_str(&config.headers).map_err(|_| "headers")?;
    let mut headers = HeaderMap::new();
    for (name, value) in values {
        let name = HeaderName::from_bytes(replace(&name, vars, false, REQUEST_LIMIT)?.as_bytes())
            .map_err(|_| "headers")?;
        let previous = headers.get(&name).map_or(0, |value: &HeaderValue| {
            name.as_str().len() + value.as_bytes().len()
        });
        let value = HeaderValue::from_str(&replace(&value, vars, false, remaining + previous)?)
            .map_err(|_| "headers")?;
        header(&mut headers, &mut remaining, name, value)?;
    }
    if method != Method::GET {
        let body: Map<String, Value> = serde_json::from_str(&config.body).map_err(|_| "body")?;
        let form = config.content_type == "form";
        let content_type = if form {
            "application/x-www-form-urlencoded"
        } else {
            "application/json"
        };
        header(
            &mut headers,
            &mut remaining,
            CONTENT_TYPE,
            HeaderValue::from_static(content_type),
        )?;
        let mut output = Vec::new();
        if form {
            for (index, (key, value)) in body.iter().enumerate() {
                if index > 0 {
                    append(&mut output, &mut remaining, b"&", Encoding::Raw)?;
                }
                expand(key, vars, |part, _| {
                    append(&mut output, &mut remaining, part.as_bytes(), Encoding::Form)
                })?;
                append(&mut output, &mut remaining, b"=", Encoding::Raw)?;
                if let Value::String(value) = value {
                    expand(value, vars, |part, _| {
                        append(&mut output, &mut remaining, part.as_bytes(), Encoding::Form)
                    })?;
                } else {
                    json_value(value, vars, &mut output, &mut remaining, Encoding::Form)?;
                }
            }
        } else {
            json_value(
                &Value::Object(body),
                vars,
                &mut output,
                &mut remaining,
                Encoding::Raw,
            )?;
        }
        *request.body_mut() = Some(output.into());
    }
    *request.headers_mut() = headers;
    Ok(request)
}

pub(super) fn validate(config: &NotificationConfig) -> StorageResult<()> {
    config.validate()?;
    let vars: Variables = NODE_VARIABLES
        .into_iter()
        .map(|key| (key, "1".into()))
        .collect();
    request(config, &vars).map(|_| ()).map_err(|field| {
        NotificationError::Validation(BTreeMap::from([(field.into(), "invalid".into())])).into()
    })
}

#[derive(Clone)]
struct Delivery {
    outbound: Outbound,
    permits: Arc<Semaphore>,
    stop: CancellationToken,
}

impl Delivery {
    async fn send(
        &self,
        config: &NotificationConfig,
        message: &Message,
        language: &str,
    ) -> Result<(), OutboundError> {
        let _permit = tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err(OutboundError::Request),
            permit = self.permits.acquire() => permit.map_err(|_| OutboundError::Request)?,
        };
        let vars = variables(
            message,
            language,
            config.format_units,
            chrono::Utc::now().timestamp_millis(),
        );
        let request = request(config, &vars).map_err(|_| OutboundError::Request)?;
        tokio::select! {
            biased;
            _ = self.stop.cancelled() => Err(OutboundError::Request),
            result = self.outbound.execute(request, config.verify_tls) => result.map(|_| ()),
        }
    }
}

struct Job {
    group_id: i64,
    message: Message,
}

#[derive(Clone)]
pub(super) struct Notifier {
    database: Arc<Database>,
    hub: AgentHub,
    delivery: Delivery,
    sender: mpsc::Sender<Job>,
}

impl Notifier {
    pub(super) fn start(
        database: Arc<Database>,
        hub: AgentHub,
        outbound: Outbound,
        stop: CancellationToken,
    ) -> (Self, JoinHandle<()>) {
        let (sender, mut receiver) = mpsc::channel::<Job>(QUEUE_CAPACITY);
        let delivery = Delivery {
            outbound,
            permits: Arc::new(Semaphore::new(SEND_CONCURRENCY)),
            stop: stop.clone(),
        };
        let notifier = Self {
            database: database.clone(),
            hub,
            delivery: delivery.clone(),
            sender,
        };
        let task = tokio::spawn(async move {
            let mut active = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => break,
                    Some(result) = active.join_next(), if !active.is_empty() => {
                        if result.is_err() { tracing::warn!("通知发送任务结束异常"); }
                    }
                    job = receiver.recv(), if active.len() < SEND_CONCURRENCY => {
                        let Some(job) = job else { break };
                        let database = database.clone();
                        let sender = delivery.clone();
                        active.spawn(async move {
                            let delivery = match notification::delivery(&database, job.group_id).await {
                                Ok(Some(delivery)) => delivery,
                                Ok(None) => return,
                                Err(_) => { tracing::warn!(group_id = job.group_id, "读取通知组失败"); return; }
                            };
                            let (language, notifications) = delivery;
                            for id in notifications {
                                let notification = match notification::delivery_notification(&database, job.group_id, id).await {
                                    Ok(Some(notification)) => notification,
                                    Ok(None) => continue,
                                    Err(_) => { tracing::warn!(notification_id = id, "读取通知失败"); continue; }
                                };
                                if let Err(error) = sender.send(&notification.config, &job.message, &language).await {
                                    tracing::warn!(notification_id = id, %error, "通知发送失败");
                                }
                            }
                        });
                    }
                }
            }
            active.shutdown().await;
        });
        (notifier, task)
    }

    pub(super) fn enqueue(&self, group_id: Option<i64>, message: Message) {
        let Some(group_id) = group_id else { return };
        match self.sender.try_send(Job { group_id, message }) {
            Ok(()) => (),
            Err(mpsc::error::TrySendError::Full(_)) => {
                tracing::warn!(group_id, "通知队列已满，丢弃消息")
            }
            Err(mpsc::error::TrySendError::Closed(_)) => (),
        }
    }

    pub(super) async fn test(&self, config: &NotificationConfig) -> Result<(), OutboundError> {
        tokio::select! {
            biased;
            _ = self.delivery.stop.cancelled() => Err(OutboundError::Request),
            result = async {
                let language = self.database.read(|connection| {
                    let raw: String = connection.query_row(
                        "SELECT value FROM settings WHERE key = 'language'", [],
                        |row| row.get(0),
                    )?;
                    Ok(serde_json::from_str::<String>(&raw)?)
                }).await.map_err(|_| OutboundError::Configuration)?;
                self.delivery.send(config, &Message { body: MessageBody::Test, node: None }, &language).await
            } => result,
        }
    }

    pub(super) async fn capture_node(&self, id: i64) -> StorageResult<Option<NodeContext>> {
        let mut node = self
            .database
            .read(move |connection| {
                let row = connection
                    .query_row(
                        "SELECT id,name,ipv4,ipv6,host_info,last_metrics FROM nodes WHERE id=?1",
                        [id],
                        |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, Option<String>>(2)?,
                                row.get::<_, Option<String>>(3)?,
                                row.get::<_, Option<String>>(4)?,
                                row.get::<_, Option<String>>(5)?,
                            ))
                        },
                    )
                    .optional()?;
                row.map(|(id, name, ipv4, ipv6, host, metrics)| {
                    Ok(NodeContext {
                        id,
                        name,
                        ipv4,
                        ipv6,
                        host: host.map(|value| serde_json::from_str(&value)).transpose()?,
                        metrics: metrics
                            .map(|value| serde_json::from_str(&value))
                            .transpose()?,
                    })
                })
                .transpose()
            })
            .await?;
        if let Some(node) = &mut node {
            if let Some(metrics) = self.hub.node_state(id).and_then(|state| state.metrics) {
                node.metrics = Some(metrics);
            }
        }
        Ok(node)
    }
}

#[cfg(test)]
mod tests;
