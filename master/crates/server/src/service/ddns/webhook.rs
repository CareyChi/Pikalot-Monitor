use crate::service::notify;
use pikalot_core::ddns::DdnsConfig;
use reqwest::Request;
use std::collections::BTreeMap;

pub(super) fn request(
    config: &DdnsConfig,
    secret: Option<&str>,
    domain: &str,
    kind: &str,
    ip: &str,
) -> Result<Request, &'static str> {
    notify::request(
        &config.webhook(),
        &BTreeMap::from([
            ("DOMAIN", domain.to_owned()),
            ("IP", ip.to_owned()),
            ("TYPE", kind.to_owned()),
            ("ACCESS_ID", config.access_id.clone().unwrap_or_default()),
            ("ACCESS_SECRET", secret.unwrap_or_default().to_owned()),
        ]),
    )
}
