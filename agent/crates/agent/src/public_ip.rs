use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
    time::Duration,
};

use pikalot_protocol::{envelope::Payload, PublicIp};
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::Policy,
    Client, Url,
};
use tokio::{
    net::lookup_host,
    time::{interval_at, Instant, MissedTickBehavior},
};

use crate::{AgentError, Session};

const SOURCES: [&str; 4] = [
    "https://blog.cloudflare.com/cdn-cgi/trace",
    "https://developers.cloudflare.com/cdn-cgi/trace",
    "https://hostinger.com/cdn-cgi/trace",
    "https://ahrefs.com/cdn-cgi/trace",
];
const BODY_LIMIT: usize = 64 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy)]
enum Family {
    V4,
    V6,
}

impl Family {
    fn accepts(self, address: IpAddr) -> bool {
        match address {
            IpAddr::V4(_) => matches!(self, Self::V4),
            IpAddr::V6(address) => matches!(self, Self::V6) && address.to_ipv4_mapped().is_none(),
        }
    }

    fn client(self) -> reqwest::Result<Client> {
        let local = match self {
            Self::V4 => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            Self::V6 => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        };
        Client::builder()
            .local_address(local)
            .dns_resolver(Arc::new(self))
            .no_proxy()
            .redirect(Policy::none())
            .retry(reqwest::retry::never())
            .pool_max_idle_per_host(0)
            .timeout(REQUEST_TIMEOUT)
            .build()
    }
}

impl Resolve for Family {
    fn resolve(&self, name: Name) -> Resolving {
        let family = *self;
        Box::pin(async move {
            let addresses: Vec<_> = lookup_host((name.as_str(), 0))
                .await?
                .filter(|addr| family.accepts(addr.ip()))
                .collect();
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

struct Lookup {
    v4: Client,
    v6: Client,
    last: PublicIp,
}

impl Lookup {
    fn new(use_ipv6_for_region: bool) -> reqwest::Result<Self> {
        Ok(Self {
            v4: Family::V4.client()?,
            v6: Family::V6.client()?,
            last: PublicIp {
                use_ipv6_for_region,
                ..Default::default()
            },
        })
    }

    async fn refresh(&mut self, v4_urls: &[Url], v6_urls: &[Url]) -> Option<PublicIp> {
        let (v4, v6) = tokio::join!(
            lookup(&self.v4, Family::V4, v4_urls),
            lookup(&self.v6, Family::V6, v6_urls),
        );
        tracing::debug!(
            ipv4_found = v4.is_some(),
            ipv6_found = v6.is_some(),
            "公网地址查询结束"
        );
        if let Some(ip) = v4 {
            self.last.ipv4 = Some(ip.to_string());
        }
        if let Some(ip) = v6 {
            self.last.ipv6 = Some(ip.to_string());
        }
        (self.last.ipv4.is_some() || self.last.ipv6.is_some()).then(|| self.last.clone())
    }
}

async fn lookup(client: &Client, family: Family, urls: &[Url]) -> Option<IpAddr> {
    for url in urls {
        // IP 字面量不经过 DNS 解析器。
        if url
            .host_str()
            .and_then(|host| host.trim_matches(['[', ']']).parse().ok())
            .is_some_and(|ip| !family.accepts(ip))
        {
            continue;
        }
        match fetch(client, url, family).await {
            Ok(ip) => return Some(ip),
            Err(error) => tracing::debug!(%url, ?error, "公网地址来源不可用"),
        }
    }
    None
}

async fn fetch(client: &Client, url: &Url, family: Family) -> Result<IpAddr, AgentError> {
    let mut response = client.get(url.clone()).send().await?;
    if !response.status().is_success() {
        return Err(format!("公网地址响应状态为 {}", response.status()).into());
    }
    if response
        .content_length()
        .is_some_and(|length| length > BODY_LIMIT as u64)
    {
        return Err("公网地址响应超过 64 KiB".into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > BODY_LIMIT - body.len() {
            return Err("公网地址响应超过 64 KiB".into());
        }
        body.extend_from_slice(&chunk);
    }
    let body = std::str::from_utf8(&body)?;
    let address: IpAddr = body
        .lines()
        .find_map(|line| line.strip_prefix("ip="))
        .unwrap_or(body)
        .trim()
        .parse()?;
    if !family.accepts(address) {
        return Err("公网地址响应的地址族不符".into());
    }
    Ok(address)
}

pub(crate) async fn report(session: Session, use_ipv6_for_region: bool) -> Result<(), AgentError> {
    let urls = SOURCES.map(|url| Url::parse(url).expect("公网地址服务 URL 有效"));
    let mut lookup = Lookup::new(use_ipv6_for_region)?;
    let mut settings = session.subscribe_config();
    let mut seconds = settings.borrow_and_update().ip_report_period_secs;
    let mut last_report = Instant::now();
    let mut ticks = interval_at(last_report, Duration::from_secs(seconds.into()));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            changed = async {
                Ok::<_, tokio::sync::watch::error::RecvError>(
                    settings.wait_for(|config| config.ip_report_period_secs != seconds)
                        .await?.ip_report_period_secs
                )
            } => {
                seconds = changed?;
                let period = Duration::from_secs(seconds.into());
                ticks = interval_at(last_report + period, period);
                ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
            }
            _ = ticks.tick() => {
                last_report = Instant::now();
                if let Some(message) = lookup.refresh(&urls, &urls).await {
                    session.send(Payload::PublicIp(message)).await?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        task::JoinHandle,
    };

    async fn endpoint(bind: &str, replies: Vec<(&'static str, String)>) -> (Url, JoinHandle<()>) {
        let listener = TcpListener::bind(bind).await.unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let server = tokio::spawn(async move {
            for (path, response) in replies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(stream.read_u8().await.unwrap());
                }
                assert!(request.starts_with(format!("GET /{path} HTTP/1.1\r\n").as_bytes()));
                let result = stream.write_all(response.as_bytes()).await;
                if response.len() <= BODY_LIMIT {
                    result.unwrap();
                }
            }
        });
        (base, server)
    }

    fn response(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    #[tokio::test]
    async fn accepts_trace_and_plain_responses_and_rejects_invalid_responses() {
        let too_large = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n10001\r\n{}\r\n0\r\n\r\n",
            "a".repeat(BODY_LIMIT + 1),
        );
        let (base, server) = endpoint(
            "127.0.0.1:0",
            vec![
                (
                    "trace",
                    response("200 OK", "h=example.com\nip=192.0.2.10\n"),
                ),
                ("plain", response("200 OK", " 192.0.2.11\r\n")),
                ("invalid", response("200 OK", "ip=invalid")),
                ("wrong-family", response("200 OK", "ip=2001:db8::1")),
                ("status", response("503 Service Unavailable", "192.0.2.12")),
                (
                    "redirect",
                    "HTTP/1.1 302 Found\r\nLocation: /plain\r\nContent-Length: 0\r\n\r\n".into(),
                ),
                ("oversize", response("200 OK", &"a".repeat(BODY_LIMIT + 1))),
                ("chunked", too_large),
            ],
        )
        .await;
        let client = Family::V4.client().unwrap();
        for (path, expected) in [("trace", "192.0.2.10"), ("plain", "192.0.2.11")] {
            let address = fetch(&client, &base.join(path).unwrap(), Family::V4)
                .await
                .unwrap();
            assert_eq!(address.to_string(), expected);
        }
        for path in [
            "invalid",
            "wrong-family",
            "status",
            "redirect",
            "oversize",
            "chunked",
        ] {
            assert!(
                fetch(&client, &base.join(path).unwrap(), Family::V4)
                    .await
                    .is_err(),
                "{path}"
            );
        }
        server.await.unwrap();
    }

    #[tokio::test]
    async fn tries_sources_in_order_and_retains_only_this_connections_last_addresses() {
        let (v4, server4) = endpoint(
            "127.0.0.1:0",
            vec![
                ("first", response("200 OK", "invalid")),
                ("second", response("200 OK", "192.0.2.10")),
                ("first", response("200 OK", "192.0.2.20")),
            ],
        )
        .await;
        let (mut v6, server6) = endpoint(
            "127.0.0.1:0",
            vec![
                ("first", response("200 OK", "2001:db8::1")),
                ("first", response("200 OK", "invalid")),
                ("second", response("503 Service Unavailable", "")),
            ],
        )
        .await;
        // 用独立的回环服务模拟 IPv6 响应，使回退测试不依赖主机启用 IPv6。
        let port = v6.port().unwrap();
        v6.set_host(Some("example.com")).unwrap();
        let v6_client = Client::builder()
            .no_proxy()
            .timeout(REQUEST_TIMEOUT)
            .resolve("example.com", (Ipv4Addr::LOCALHOST, port).into())
            .build()
            .unwrap();
        let urls = |base: Url| ["first", "second"].map(|path| base.join(path).unwrap());
        let (v4, v6) = (urls(v4), urls(v6));
        let mut lookup = Lookup::new(true).unwrap();
        lookup.v6 = v6_client;
        assert!(lookup.refresh(&[], &[]).await.is_none());
        for (a, b, expected) in [
            (&v4[..], &v6[..], "192.0.2.10"),
            (&v4[..], &v6[..], "192.0.2.20"),
            (&[][..], &[][..], "192.0.2.20"),
        ] {
            assert_eq!(
                lookup.refresh(a, b).await,
                Some(PublicIp {
                    ipv4: Some(expected.into()),
                    ipv6: Some("2001:db8::1".into()),
                    use_ipv6_for_region: true,
                })
            );
        }
        server4.await.unwrap();
        server6.await.unwrap();
    }
}
