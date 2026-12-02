use super::{DdnsService, Failure};
use pikalot_core::{ddns::StoredProfile, notification::NotificationConfig};
use serde_json::json;
use std::collections::BTreeMap;

pub(super) async fn update(
    service: &DdnsService,
    profile: &StoredProfile,
    domain: &str,
    ip: &str,
) -> Result<(), Failure> {
    let config = NotificationConfig {
        name: String::new(),
        url: service.endpoints.he.to_string(),
        method: "POST".into(),
        content_type: "form".into(),
        headers: "{}".into(),
        body: json!({
            "hostname":domain,
            "password":profile.access_secret.as_deref().ok_or(Failure::Configuration)?,
            "myip":ip,
        })
        .to_string(),
        verify_tls: true,
        format_units: false,
    };
    let request = super::super::notify::request(&config, &BTreeMap::new())
        .map_err(|_| Failure::Configuration)?;
    let response = service.outbound.execute(request, true).await?;
    let text = std::str::from_utf8(&response.body).map_err(|_| Failure::Response)?;
    match text.split_whitespace().next() {
        Some("good" | "nochg") => Ok(()),
        Some(_) => Err(Failure::Upstream),
        None => Err(Failure::Response),
    }
}
