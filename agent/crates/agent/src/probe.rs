use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::{stream, StreamExt};
use pikalot_protocol::{
    envelope::Payload, probe_result::Certificate, ProbeResult, ProbeTask, ProbeType,
};
use reqwest::{redirect, retry, Client, Url};
use rustls::{
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
    ClientConfig, DigitallySignedStruct, Error, SignatureScheme,
};
use rustls_platform_verifier::Verifier;
use sha2::{Digest, Sha256};
use tokio::{
    net::{lookup_host, TcpStream},
    sync::mpsc,
    time::{timeout, Instant},
};
use x509_parser::{certificate::X509Certificate, prelude::FromDer};

use crate::{AgentError, SendError, Session};

mod icmp;
#[cfg(any(target_os = "linux", test))]
mod large_tcp;
#[cfg(target_os = "linux")]
mod linux_timestamp;
mod tcp_info;

const CONCURRENCY: usize = 64;
const TCP_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) async fn report(session: Session, receiver: mpsc::UnboundedReceiver<ProbeTask>) {
    stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|task| (task, receiver))
    })
    .for_each_concurrent(CONCURRENCY, |task| {
        let session = &session;
        async move {
            let result = execute(&task).await;
            match session.send(Payload::ProbeResult(result)).await {
                Ok(_) | Err(SendError::Disconnected) => {}
                Err(error) => tracing::warn!(%error, "监测结果发送失败"),
            }
        }
    })
    .await;
}

fn result_for(task: &ProbeTask) -> ProbeResult {
    ProbeResult {
        task_id: task.task_id,
        service_id: task.service_id,
        ..Default::default()
    }
}

async fn execute(task: &ProbeTask) -> ProbeResult {
    let mut result = result_for(task);
    let outcome = match ProbeType::try_from(task.r#type).expect("监测类型已校验") {
        ProbeType::Tcp => tcp(task, &mut result).await,
        ProbeType::Http => http_probe(&task.target, &mut result).await,
        ProbeType::Icmp => icmp::probe(&task.target).await,
        _ => unreachable!("监测类型已校验"),
    };
    match outcome {
        Ok(delay) => {
            result.success = true;
            result.latency_ms = Some(delay.as_secs_f64() * 1000.0);
        }
        Err(error) => result.error = error_message(error.as_ref()),
    }
    result
}

fn error_message(error: &(dyn std::error::Error + 'static)) -> String {
    let mut message = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        message.push_str(&format!(": {cause}"));
        source = cause.source();
    }
    message
}

async fn resolve(host: &str, port: u16) -> Result<SocketAddr, AgentError> {
    let mut addresses = lookup_host((host, port)).await?;
    let first = addresses.next().ok_or("目标域名没有可用地址")?;
    if first.is_ipv4() {
        return Ok(first);
    }
    Ok(addresses.find(SocketAddr::is_ipv4).unwrap_or(first))
}

async fn tcp(task: &ProbeTask, _result: &mut ProbeResult) -> Result<Duration, AgentError> {
    timeout(TCP_TIMEOUT, async {
        let (host, port) = task.target.rsplit_once(':').expect("TCP 目标已校验");
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let addr = resolve(host, port.parse().expect("TCP 端口已校验")).await?;
        #[cfg(target_os = "linux")]
        if let SocketAddr::V4(addr) = addr {
            if task.large_packet {
                let size = task.packet_size.expect("大包尺寸已校验") as u16;
                return large_tcp::run(addr, size, &mut _result.large_packet_used).await;
            }
        }
        let stream = TcpStream::connect(addr).await?;
        tcp_info::rtt(&stream)
    })
    .await?
}

#[derive(Debug)]
struct CapturedCertificate {
    der: CertificateDer<'static>,
    verified: bool,
}

type LeafCertificate = Arc<Mutex<Option<CapturedCertificate>>>;

async fn http_probe(target: &str, result: &mut ProbeResult) -> Result<Duration, AgentError> {
    http_probe_with_verifier(
        target,
        result,
        || {
            Ok(Verifier::new(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))?)
        },
        HTTP_TIMEOUT,
    )
    .await
}

async fn http_probe_with_verifier(
    target: &str,
    result: &mut ProbeResult,
    verifier: impl FnOnce() -> Result<Verifier, AgentError>,
    deadline: Duration,
) -> Result<Duration, AgentError> {
    let leaf = LeafCertificate::default();
    let outcome = http(target, &leaf, verifier, deadline).await;
    let leaf = leaf.lock().expect("叶证书锁未中毒").take();
    if let Some(captured) = leaf {
        match parse_certificate(captured.der.as_ref(), captured.verified) {
            Ok(certificate) => result.certificate = Some(certificate),
            Err(error) => {
                return Err(match outcome {
                    Ok(_) => error,
                    Err(cause) => {
                        format!("{}，证书解析失败：{error}", error_message(cause.as_ref())).into()
                    }
                });
            }
        }
    }
    outcome
}

async fn http(
    target: &str,
    leaf: &LeafCertificate,
    verifier: impl FnOnce() -> Result<Verifier, AgentError>,
    deadline: Duration,
) -> Result<Duration, AgentError> {
    timeout(deadline, async {
        let start = Instant::now();
        let url = Url::parse(target)?;
        let mut builder = Client::builder()
            .redirect(redirect::Policy::none())
            .retry(retry::never())
            .no_proxy()
            .pool_max_idle_per_host(0);
        if let Some(host) = url.domain() {
            builder = builder.resolve(host, resolve(host, 0).await?);
        }
        if url.scheme() == "https" {
            builder = builder.tls_backend_preconfigured(http_tls(Arc::clone(leaf), verifier()?)?);
        }
        let mut response = builder.build()?.get(url).send().await?;
        let status = response.status();
        while response.chunk().await?.is_some() {}
        if !(200..400).contains(&status.as_u16()) {
            return Err(format!("HTTP {status}").into());
        }
        Ok(start.elapsed())
    })
    .await?
}

fn parse_certificate(der: &[u8], verified: bool) -> Result<Certificate, AgentError> {
    let (_, certificate) =
        X509Certificate::from_der(der).map_err(|error| format!("无法解析叶证书 DER：{error}"))?;
    let seconds = u64::try_from(certificate.validity().not_after.timestamp())?;
    Ok(Certificate {
        not_after: seconds * 1000,
        issuer: certificate.issuer().to_string(),
        sha256: format!("{:x}", Sha256::digest(der)),
        verified: Some(verified),
    })
}

fn http_tls(leaf: LeafCertificate, platform: Verifier) -> Result<ClientConfig, AgentError> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    Ok(ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(CaptureCertificate { platform, leaf }))
        .with_no_client_auth())
}

#[derive(Debug)]
struct CaptureCertificate {
    platform: Verifier,
    leaf: LeafCertificate,
}

impl CaptureCertificate {
    fn record_signature(
        &self,
        outcome: Result<HandshakeSignatureValid, Error>,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.leaf
            .lock()
            .expect("叶证书锁未中毒")
            .as_mut()
            .expect("握手签名前已取得服务器证书")
            .verified = outcome.is_ok();
        outcome
    }
}

impl ServerCertVerifier for CaptureCertificate {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        *self.leaf.lock().expect("叶证书锁未中毒") = Some(CapturedCertificate {
            der: end_entity.clone().into_owned(),
            verified: false,
        });
        self.platform
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let outcome = self
            .platform
            .verify_tls12_signature(message, cert, signature);
        self.record_signature(outcome)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let outcome = self
            .platform
            .verify_tls13_signature(message, cert, signature);
        self.record_signature(outcome)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.platform.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests;
