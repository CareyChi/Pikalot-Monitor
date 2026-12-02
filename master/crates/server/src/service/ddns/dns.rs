use super::Failure;
use hickory_resolver::{
    config::{NameServerConfig, ResolverConfig},
    net::runtime::TokioRuntimeProvider,
    proto::rr::RecordType,
    TokioResolver,
};
use pikalot_core::settings::p5::{normalize_hostname, parse_dns_server};
use std::time::Duration;

pub(super) struct ZoneResolver(TokioResolver);

impl ZoneResolver {
    pub(super) fn new(servers: &[String]) -> Result<Self, Failure> {
        let builder = if servers.is_empty() {
            TokioResolver::builder_tokio().map_err(|_| Failure::Dns)?
        } else {
            let servers = servers
                .iter()
                .map(|value| {
                    let address = parse_dns_server(value).ok_or(Failure::Configuration)?;
                    let mut server = NameServerConfig::udp_and_tcp(address.ip());
                    for connection in &mut server.connections {
                        connection.port = address.port();
                    }
                    Ok(server)
                })
                .collect::<Result<Vec<_>, Failure>>()?;
            TokioResolver::builder_with_config(
                ResolverConfig::from_name_servers(servers),
                TokioRuntimeProvider::default(),
            )
        };
        Ok(Self(builder.build().map_err(|_| Failure::Dns)?))
    }

    pub(super) async fn zone(&self, domain: &str) -> Result<String, Failure> {
        tokio::time::timeout(Duration::from_secs(10), self.find(domain))
            .await
            .map_err(|_| Failure::Dns)?
    }

    async fn find(&self, domain: &str) -> Result<String, Failure> {
        let mut candidate = domain;
        loop {
            match self.0.soa_lookup(format!("{candidate}.")).await {
                Ok(lookup) => {
                    for record in lookup.answers().iter().chain(lookup.authorities()) {
                        if record.record_type() == RecordType::SOA {
                            if let Some(zone) = ancestor(&record.name.to_ascii(), domain) {
                                return Ok(zone);
                            }
                        }
                    }
                }
                Err(error) if error.is_no_records_found() || error.is_nx_domain() => {
                    if let Some(soa) = error.into_soa() {
                        if let Some(zone) = ancestor(&soa.name.to_ascii(), domain) {
                            return Ok(zone);
                        }
                    }
                }
                Err(_) => return Err(Failure::Dns),
            }
            let Some((_, parent)) = candidate.split_once('.') else {
                return Err(Failure::Dns);
            };
            candidate = parent;
        }
    }
}

fn ancestor(zone: &str, domain: &str) -> Option<String> {
    let zone = normalize_hostname(zone)?;
    (domain == zone || domain.ends_with(&format!(".{zone}"))).then_some(zone)
}
