use super::{DdnsService, Failure};
use pikalot_core::ddns::StoredProfile;
use reqwest::{
    header::{AUTHORIZATION, CONTENT_TYPE},
    Method, Request,
};
use serde_json::{json, Value};

const PAGE_SIZE: usize = 100;

fn request(
    service: &DdnsService,
    profile: &StoredProfile,
    method: Method,
    path: &[&str],
    query: &[(&str, String)],
    body: Option<Value>,
) -> Result<Request, Failure> {
    let mut url = service.endpoints.cloudflare.clone();
    url.path_segments_mut()
        .map_err(|_| Failure::Configuration)?
        .pop_if_empty()
        .extend(path.iter().copied());
    url.query_pairs_mut().extend_pairs(query);
    let mut request = Request::new(method, url);
    let token = profile
        .access_secret
        .as_deref()
        .ok_or(Failure::Configuration)?;
    request.headers_mut().insert(
        AUTHORIZATION,
        format!("Bearer {token}")
            .parse()
            .map_err(|_| Failure::Configuration)?,
    );
    if let Some(body) = body {
        request
            .headers_mut()
            .insert(CONTENT_TYPE, "application/json".parse().unwrap());
        *request.body_mut() = Some(
            serde_json::to_vec(&body)
                .map_err(|_| Failure::Configuration)?
                .into(),
        );
    }
    Ok(request)
}

fn result(body: &Value) -> Result<&Value, Failure> {
    if body.get("success").and_then(Value::as_bool) != Some(true) {
        return Err(Failure::Upstream);
    }
    body.get("result").ok_or(Failure::Response)
}

fn id(value: &Value) -> Result<&str, Failure> {
    value
        .get("id")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or(Failure::Response)
}

fn more(body: &Value, page: u64, count: usize, page_size: usize) -> Result<bool, Failure> {
    match body
        .get("result_info")
        .and_then(|info| info.get("total_pages"))
    {
        Some(total) => Ok(page < total.as_u64().ok_or(Failure::Response)?),
        None => Ok(count == page_size),
    }
}

async fn zone_id(
    service: &DdnsService,
    profile: &StoredProfile,
    zone: &str,
) -> Result<String, Failure> {
    let mut found = None;
    let mut page = 1_u64;
    loop {
        let body = service
            .json(request(
                service,
                profile,
                Method::GET,
                &["zones"],
                &[
                    ("name", zone.into()),
                    ("status", "active".into()),
                    ("page", page.to_string()),
                    ("per_page", "50".into()),
                ],
                None,
            )?)
            .await?;
        let zones = result(&body)?.as_array().ok_or(Failure::Response)?;
        for value in zones {
            let name = value
                .get("name")
                .and_then(Value::as_str)
                .ok_or(Failure::Response)?;
            if name.eq_ignore_ascii_case(zone) {
                if found.is_some() {
                    return Err(Failure::Response);
                }
                found = Some(id(value)?.to_owned());
            }
        }
        if !more(&body, page, zones.len(), 50)? {
            return found.ok_or(Failure::Upstream);
        }
        page = page.checked_add(1).ok_or(Failure::Response)?;
    }
}

pub(super) async fn update(
    service: &DdnsService,
    profile: &StoredProfile,
    domain: &str,
    zone: &str,
    kind: &str,
    ip: &str,
) -> Result<(), Failure> {
    let zone = zone_id(service, profile, zone).await?;
    let mut page = 1_u64;
    let mut found = false;
    loop {
        let body = service
            .json(request(
                service,
                profile,
                Method::GET,
                &["zones", &zone, "dns_records"],
                &[
                    ("name.exact", domain.into()),
                    ("type", kind.into()),
                    ("order", "created_on".into()),
                    ("direction", "asc".into()),
                    ("page", page.to_string()),
                    ("per_page", PAGE_SIZE.to_string()),
                ],
                None,
            )?)
            .await?;
        let records = result(&body)?.as_array().ok_or(Failure::Response)?;
        for record in records {
            let name = record
                .get("name")
                .and_then(Value::as_str)
                .ok_or(Failure::Response)?;
            let record_type = record
                .get("type")
                .and_then(Value::as_str)
                .ok_or(Failure::Response)?;
            if !name.trim_end_matches('.').eq_ignore_ascii_case(domain) || record_type != kind {
                continue;
            }
            let record_id = id(record)?;
            let updated = service
                .json(request(
                    service,
                    profile,
                    Method::PATCH,
                    &["zones", &zone, "dns_records", record_id],
                    &[],
                    Some(json!({"content":ip,"ttl":60})),
                )?)
                .await?;
            id(result(&updated)?)?;
            found = true;
        }
        if !more(&body, page, records.len(), PAGE_SIZE)? {
            break;
        }
        page = page.checked_add(1).ok_or(Failure::Response)?;
    }
    if !found {
        let created = service
            .json(request(
                service,
                profile,
                Method::POST,
                &["zones", &zone, "dns_records"],
                &[],
                Some(json!({"name":domain,"type":kind,"content":ip,"ttl":60,"proxied":false})),
            )?)
            .await?;
        id(result(&created)?)?;
    }
    Ok(())
}
