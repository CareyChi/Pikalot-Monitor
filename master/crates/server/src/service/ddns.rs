mod api;
mod cloudflare;
mod dns;
mod he;
mod tencentcloud;
mod webhook;
pub(super) use api::mount;

use super::{
    agent::{AgentHub, NodeEvent},
    outbound::{Outbound, OutboundError},
};
use pikalot_core::{
    ddns::{self, StoredProfile},
    settings,
    storage::Database,
};
use reqwest::{Request, Url};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    fmt,
    sync::Arc,
};
use tokio::{
    sync::broadcast,
    task::{Id, JoinHandle, JoinSet},
};
use tokio_util::sync::CancellationToken;

const WORKERS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Addresses {
    ipv4: Option<String>,
    ipv6: Option<String>,
}

#[derive(Clone)]
struct Endpoints {
    cloudflare: Url,
    tencentcloud: Url,
    he: Url,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            cloudflare: Url::parse("https://api.cloudflare.com/client/v4/").unwrap(),
            tencentcloud: Url::parse("https://dnspod.tencentcloudapi.com/").unwrap(),
            he: Url::parse("https://dyn.dns.he.net/nic/update").unwrap(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Failure {
    Configuration,
    Dns,
    Upstream,
    Response,
    Http(OutboundError),
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration => formatter.write_str("DDNS 配置无效"),
            Self::Dns => formatter.write_str("DDNS 区域查询失败"),
            Self::Upstream => formatter.write_str("DDNS 提供商拒绝更新"),
            Self::Response => formatter.write_str("DDNS 提供商响应无效"),
            Self::Http(error) => write!(formatter, "{error}"),
        }
    }
}

impl From<OutboundError> for Failure {
    fn from(value: OutboundError) -> Self {
        Self::Http(value)
    }
}

#[derive(Clone)]
pub(super) struct DdnsService {
    database: Arc<Database>,
    outbound: Outbound,
    endpoints: Endpoints,
}

impl DdnsService {
    pub(super) fn start(
        database: Arc<Database>,
        hub: AgentHub,
        outbound: Outbound,
        stop: CancellationToken,
    ) -> JoinHandle<()> {
        let events = hub.subscribe_events();
        let service = Self {
            database,
            outbound,
            endpoints: Endpoints::default(),
        };
        tokio::spawn(service.run(events, stop))
    }

    async fn run(self, mut events: broadcast::Receiver<NodeEvent>, stop: CancellationToken) {
        let mut pending = HashMap::new();
        let mut order = VecDeque::new();
        let mut active: HashMap<Id, i64> = HashMap::new();
        let mut workers = JoinSet::new();
        loop {
            while active.len() < WORKERS {
                let Some(index) = order
                    .iter()
                    .position(|node| !active.values().any(|id| id == node))
                else {
                    break;
                };
                let node = order.remove(index).unwrap();
                let addresses = pending.remove(&node).unwrap();
                let service = self.clone();
                let cancellation = stop.clone();
                let handle = workers.spawn(async move {
                    tokio::select! {
                        biased;
                        () = cancellation.cancelled() => {}
                        () = service.update_node(node, addresses) => {}
                    }
                });
                active.insert(handle.id(), node);
            }
            tokio::select! {
                biased;
                () = stop.cancelled() => break,
                result = workers.join_next_with_id(), if !active.is_empty() => {
                    match result {
                        Some(Ok((id, ()))) => { active.remove(&id); }
                        Some(Err(error)) => {
                            active.remove(&error.id());
                            tracing::warn!("DDNS 更新工作异常退出");
                        }
                        None => break,
                    }
                }
                event = events.recv() => match event {
                    Ok(NodeEvent::PublicIpChanged(event))
                        if event.old_ipv4 != event.ipv4 || event.old_ipv6 != event.ipv6 => {
                        enqueue(&mut pending, &mut order, event.node_id, Addresses {
                            ipv4: event.ipv4,
                            ipv6: event.ipv6,
                        });
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let current = self.database.read(|connection| {
                            Ok(connection.prepare(
                                "SELECT id,ipv4,ipv6 FROM nodes WHERE enable_ddns=1"
                            )?.query_map([], |row| {
                                Ok((row.get(0)?, Addresses { ipv4: row.get(1)?, ipv6: row.get(2)? }))
                            })?.collect::<rusqlite::Result<Vec<_>>>()?)
                        }).await;
                        match current {
                            Ok(nodes) => for (id, addresses) in nodes {
                                enqueue(&mut pending, &mut order, id, addresses);
                            },
                            Err(_) => tracing::warn!("读取 DDNS 节点地址失败"),
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        }
        workers.abort_all();
        while workers.join_next().await.is_some() {}
    }

    async fn update_node(&self, node: i64, addresses: Addresses) {
        if addresses.ipv4.is_none() && addresses.ipv6.is_none() {
            return;
        }
        let profiles = match ddns::for_node(&self.database, node).await {
            Ok(profiles) => profiles,
            Err(_) => {
                tracing::warn!(node_id = node, "读取 DDNS 配置失败");
                return;
            }
        };
        let resolver = if profiles.iter().any(|profile| {
            matches!(
                profile.profile.config.provider.as_str(),
                "cloudflare" | "tencentcloud"
            )
        }) {
            let options = match settings::p5::load(&self.database).await {
                Ok(options) => options,
                Err(_) => {
                    tracing::warn!(node_id = node, "读取 DDNS DNS 设置失败");
                    return;
                }
            };
            Some(dns::ZoneResolver::new(&options.ddns_dns_servers))
        } else {
            None
        };
        for profile in profiles {
            if let Err(error) = self
                .update_profile(&profile, &addresses, resolver.as_ref())
                .await
            {
                tracing::warn!(node_id = node, profile_id = profile.profile.id, %error, "DDNS 更新失败");
            }
        }
    }

    async fn update_profile(
        &self,
        profile: &StoredProfile,
        addresses: &Addresses,
        resolver: Option<&Result<dns::ZoneResolver, Failure>>,
    ) -> Result<(), Failure> {
        let mut failure = Failure::Configuration;
        let mut completed = 0;
        for _ in 0..profile.profile.config.max_retries {
            match self
                .attempt(profile, addresses, resolver, &mut completed)
                .await
            {
                Ok(()) => return Ok(()),
                Err(error) => failure = error,
            }
            tokio::task::yield_now().await;
        }
        Err(failure)
    }

    async fn attempt(
        &self,
        profile: &StoredProfile,
        addresses: &Addresses,
        resolver: Option<&Result<dns::ZoneResolver, Failure>>,
        completed: &mut usize,
    ) -> Result<(), Failure> {
        let config = &profile.profile.config;
        let mut index = 0;
        for (enabled, kind, ip) in [
            (config.enable_ipv4, "A", addresses.ipv4.as_deref()),
            (config.enable_ipv6, "AAAA", addresses.ipv6.as_deref()),
        ] {
            let Some(ip) = ip.filter(|_| enabled) else {
                continue;
            };
            for domain in &config.domains {
                index += 1;
                if index <= *completed {
                    continue;
                }
                match config.provider.as_str() {
                    "dummy" => {}
                    "webhook" => {
                        let request = webhook::request(
                            config,
                            profile.access_secret.as_deref(),
                            domain,
                            kind,
                            ip,
                        )
                        .map_err(|_| Failure::Configuration)?;
                        self.outbound.execute(request, true).await?;
                    }
                    "he" => he::update(self, profile, domain, ip).await?,
                    "cloudflare" | "tencentcloud" => {
                        let resolver = resolver
                            .ok_or(Failure::Dns)?
                            .as_ref()
                            .map_err(|error| *error)?;
                        let zone = resolver.zone(domain).await?;
                        if config.provider == "cloudflare" {
                            cloudflare::update(self, profile, domain, &zone, kind, ip).await?;
                        } else {
                            tencentcloud::update(self, profile, domain, &zone, kind, ip).await?;
                        }
                    }
                    _ => return Err(Failure::Configuration),
                }
                *completed = index;
            }
        }
        Ok(())
    }

    async fn json(&self, request: Request) -> Result<Value, Failure> {
        let response = self.outbound.execute(request, true).await?;
        serde_json::from_slice(&response.body).map_err(|_| Failure::Response)
    }
}

fn enqueue(
    pending: &mut HashMap<i64, Addresses>,
    order: &mut VecDeque<i64>,
    node: i64,
    addresses: Addresses,
) {
    if pending.insert(node, addresses).is_none() {
        order.push_back(node);
    }
}

#[cfg(test)]
mod tests;
