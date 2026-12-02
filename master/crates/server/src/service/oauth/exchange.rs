use super::{
    config::Provider,
    outbound::{Outbound, OutboundError},
};
use futures_util::future::BoxFuture;
use oauth2::{basic::BasicTokenType, AuthorizationCode, RedirectUrl, TokenResponse};
use reqwest::{header, Method, Request};
use serde_json::Value;

struct HttpClient(Outbound);

impl<'c> oauth2::AsyncHttpClient<'c> for HttpClient {
    type Error = OutboundError;
    type Future = BoxFuture<'static, Result<oauth2::HttpResponse, OutboundError>>;

    fn call(&'c self, request: oauth2::HttpRequest) -> Self::Future {
        let outbound = self.0.clone();
        Box::pin(async move {
            let request: Request = request.try_into().map_err(|_| OutboundError::Request)?;
            let response = outbound.execute(request, true).await?;
            let mut result = oauth2::HttpResponse::new(response.body);
            *result.status_mut() = response.status;
            *result.headers_mut() = response.headers;
            Ok(result)
        })
    }
}

pub(super) async fn external_id(
    provider: &Provider,
    outbound: &Outbound,
    callback: &str,
    code: String,
) -> Result<String, ()> {
    let redirect = RedirectUrl::new(callback.to_owned()).map_err(|_| ())?;
    let client = provider.client.clone().set_redirect_uri(redirect);
    let http_client = HttpClient(outbound.clone());
    let token = client
        .exchange_code(AuthorizationCode::new(code))
        .request_async(&http_client)
        .await
        .map_err(|_| ())?;
    if !matches!(token.token_type(), BasicTokenType::Bearer) {
        return Err(());
    }
    let mut request = Request::new(Method::GET, provider.user_info_url.clone());
    request.headers_mut().insert(
        header::ACCEPT,
        header::HeaderValue::from_static("application/json"),
    );
    request.headers_mut().insert(
        header::USER_AGENT,
        header::HeaderValue::from_static("Pikalot-Monitor"),
    );
    request.headers_mut().insert(
        header::AUTHORIZATION,
        format!("Bearer {}", token.access_token().secret())
            .parse()
            .map_err(|_| ())?,
    );
    let response = outbound.execute(request, true).await.map_err(|_| ())?;
    let value: Value = serde_json::from_slice(&response.body).map_err(|_| ())?;
    let mut id = &value;
    for key in &provider.user_id_path {
        id = id.get(key).ok_or(())?;
    }
    match id {
        Value::String(id) if !id.is_empty() => Ok(id.clone()),
        Value::Number(id) if id.is_i64() || id.is_u64() => Ok(id.to_string()),
        _ => Err(()),
    }
}
