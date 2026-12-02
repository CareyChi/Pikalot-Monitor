use reqwest::{header::HeaderMap, redirect, Client, Request, StatusCode};
use std::{error::Error, fmt, time::Duration};
use tokio::time::timeout;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const RESPONSE_LIMIT: usize = 1024 * 1024;

#[derive(Clone)]
pub(super) struct Outbound {
    verified: Client,
    unverified: Client,
    timeout: Duration,
}

pub(super) struct OutboundResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutboundError {
    Configuration,
    Timeout,
    Connection,
    Request,
    Body,
    Transport,
    Status(u16),
    ResponseTooLarge,
}

impl fmt::Display for OutboundError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration => formatter.write_str("出站客户端初始化失败"),
            Self::Timeout => formatter.write_str("出站请求超时"),
            Self::Connection => formatter.write_str("出站连接失败"),
            Self::Request => formatter.write_str("出站请求无效"),
            Self::Body => formatter.write_str("出站响应读取失败"),
            Self::Transport => formatter.write_str("出站传输失败"),
            Self::Status(status) => write!(formatter, "出站 HTTP 状态码 {status}"),
            Self::ResponseTooLarge => formatter.write_str("出站响应超过 1 MiB"),
        }
    }
}

impl Error for OutboundError {}

impl From<reqwest::Error> for OutboundError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else if error.is_connect() {
            Self::Connection
        } else if error.is_body() || error.is_decode() {
            Self::Body
        } else if error.is_builder() || error.is_request() {
            Self::Request
        } else {
            Self::Transport
        }
    }
}

impl Outbound {
    pub(super) fn new() -> Result<Self, OutboundError> {
        Self::with_timeout(REQUEST_TIMEOUT)
    }

    fn with_timeout(duration: Duration) -> Result<Self, OutboundError> {
        let build = |verify_tls: bool| {
            Client::builder()
                .redirect(redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(duration)
                .tls_danger_accept_invalid_certs(!verify_tls)
                .build()
                .map_err(|_| OutboundError::Configuration)
        };
        Ok(Self {
            verified: build(true)?,
            unverified: build(false)?,
            timeout: duration,
        })
    }

    pub(super) async fn execute(
        &self,
        request: Request,
        verify_tls: bool,
    ) -> Result<OutboundResponse, OutboundError> {
        let client = if verify_tls {
            &self.verified
        } else {
            &self.unverified
        };
        timeout(self.timeout, async {
            let mut response = client.execute(request).await?;
            let status = response.status();
            if !status.is_success() {
                return Err(OutboundError::Status(status.as_u16()));
            }
            if response
                .content_length()
                .is_some_and(|size| size > RESPONSE_LIMIT as u64)
            {
                return Err(OutboundError::ResponseTooLarge);
            }
            let headers = response.headers().clone();
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                if chunk.len() > RESPONSE_LIMIT - body.len() {
                    return Err(OutboundError::ResponseTooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(OutboundResponse {
                status,
                headers,
                body,
            })
        })
        .await
        .map_err(|_| OutboundError::Timeout)?
    }
}

#[cfg(test)]
mod tests;
