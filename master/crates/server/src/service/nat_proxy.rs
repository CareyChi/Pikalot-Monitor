use super::{
    account::AuthContext,
    agent::AgentHub,
    http::{ApiError, ErrorCode},
    relay::{NatFailure, NatLease, NatTunnel, RequestContext},
};
use axum::{
    body::{Body, HttpBody},
    extract::{FromRequestParts, Request},
    http::{header, HeaderMap, StatusCode, Uri, Version},
    response::{IntoResponse, Response},
};
use hyper::body::{Bytes, Frame, Incoming, SizeHint};
use hyper_util::rt::TokioIo;
use pikalot_core::nat::{self, NatRule};
use std::{
    pin::Pin,
    task::{Context, Poll},
};

#[derive(Clone)]
pub(super) struct NatProxy {
    auth: AuthContext,
    hub: AgentHub,
}

impl NatProxy {
    pub(super) fn new(auth: AuthContext, hub: AgentHub) -> Self {
        Self { auth, hub }
    }

    pub(super) async fn matching(&self, headers: &HeaderMap) -> Result<Option<NatRule>, ApiError> {
        let mut hosts = headers.get_all(header::HOST).iter();
        let Some(host) = hosts.next().and_then(|host| host.to_str().ok()) else {
            return Ok(None);
        };
        if hosts.next().is_some() {
            return Ok(None);
        }
        nat::matching_rule(self.auth.database(), host.into())
            .await
            .map_err(|error| {
                tracing::error!(%error, "查询穿透规则失败");
                ApiError::new(ErrorCode::Internal, "主控内部错误")
            })
    }

    pub(super) async fn forward(&self, rule: NatRule, mut request: Request) -> Response {
        let visitor_upgrade = hyper::upgrade::on(&mut request);
        let (mut parts, body) = request.into_parts();
        parts.extensions.insert(self.auth.clone());
        parts.extensions.insert(self.hub.clone());
        let context = match RequestContext::from_request_parts(&mut parts, &()).await {
            Ok(context) => context,
            Err(_) => return failure(NatFailure::BadGateway),
        };
        let path = parts
            .uri
            .path_and_query()
            .map(|path| path.as_str())
            .unwrap_or("/");
        parts.uri = match Uri::builder().path_and_query(path).build() {
            Ok(uri) => uri,
            Err(_) => return failure(NatFailure::BadGateway),
        };
        parts.version = Version::HTTP_11;
        let request = Request::from_parts(parts, body);
        let NatTunnel {
            stream,
            lease,
            tasks,
        } = match self.hub.relays().open_nat(context, rule).await {
            Ok(tunnel) => tunnel,
            Err(error) => return failure(error),
        };
        let cancellation = lease.cancellation();
        let (mut sender, connection) =
            match hyper::client::conn::http1::handshake(TokioIo::new(stream)).await {
                Ok(connection) => connection,
                Err(_) => return failure(NatFailure::BadGateway),
            };
        let stop_connection = cancellation.clone();
        tasks.spawn(async move {
            tokio::select! {
                biased;
                () = stop_connection.cancelled() => {}
                _ = connection.with_upgrades() => {}
            }
        });
        let mut response = tokio::select! {
            biased;
            () = cancellation.cancelled() => return failure(NatFailure::BadGateway),
            response = sender.send_request(request) => match response {
                Ok(response) => response,
                Err(_) => return failure(NatFailure::BadGateway),
            }
        };
        drop(sender);
        if response.status() == StatusCode::SWITCHING_PROTOCOLS {
            let upstream_upgrade = hyper::upgrade::on(&mut response);
            let (parts, _) = response.into_parts();
            tasks.spawn(async move {
                let _lease = lease;
                tokio::select! {
                    biased;
                    () = cancellation.cancelled() => {}
                    () = async {
                        if let Ok((visitor, upstream)) =
                            tokio::try_join!(visitor_upgrade, upstream_upgrade)
                        {
                            let (mut visitor_in, mut visitor_out) = tokio::io::split(TokioIo::new(visitor));
                            let (mut upstream_in, mut upstream_out) = tokio::io::split(TokioIo::new(upstream));
                            tokio::select! {
                                _ = tokio::io::copy(&mut visitor_in, &mut upstream_out) => {}
                                _ = tokio::io::copy(&mut upstream_in, &mut visitor_out) => {}
                            }
                        }
                    } => {}
                }
            });
            Response::from_parts(parts, Body::empty())
        } else {
            let (parts, body) = response.into_parts();
            Response::from_parts(
                parts,
                Body::new(TunnelBody {
                    body,
                    lease: Some(lease),
                }),
            )
        }
    }
}

fn failure(error: NatFailure) -> Response {
    match error {
        NatFailure::BadGateway => (StatusCode::BAD_GATEWAY, "Bad Gateway\n").into_response(),
        NatFailure::Timeout => (StatusCode::GATEWAY_TIMEOUT, "Gateway Timeout\n").into_response(),
        NatFailure::Blocked => {
            ApiError::new(ErrorCode::Blocked, "来源 IP 处于封禁期").into_response()
        }
    }
}

struct TunnelBody {
    body: Incoming,
    lease: Option<NatLease>,
}

impl HttpBody for TunnelBody {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let frame = Pin::new(&mut this.body).poll_frame(cx);
        if matches!(&frame, Poll::Ready(None) | Poll::Ready(Some(Err(_)))) {
            this.lease.take();
        }
        frame
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}
