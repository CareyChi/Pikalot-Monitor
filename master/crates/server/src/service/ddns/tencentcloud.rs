use super::{DdnsService, Failure};
use chrono::{DateTime, Utc};
use hmac::{Hmac, KeyInit, Mac};
use pikalot_core::ddns::StoredProfile;
use reqwest::{
    header::{AUTHORIZATION, CONTENT_TYPE, HOST},
    Method, Request, Url,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const HOST_NAME: &str = "dnspod.tencentcloudapi.com";
const CONTENT: &str = "application/json; charset=utf-8";
const SIGNED_HEADERS: &str = "content-type;host;x-tc-action";

fn hex(value: &[u8]) -> String {
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash(value: &[u8]) -> String {
    hex(&Sha256::digest(value))
}

fn hmac(key: &[u8], value: &str) -> Vec<u8> {
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    mac.update(value.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

fn signed_request(
    endpoint: Url,
    profile: &StoredProfile,
    action: &str,
    payload: Vec<u8>,
    timestamp: i64,
) -> Result<Request, Failure> {
    let date = DateTime::<Utc>::from_timestamp(timestamp, 0)
        .ok_or(Failure::Configuration)?
        .format("%Y-%m-%d")
        .to_string();
    let access_id = profile
        .profile
        .config
        .access_id
        .as_deref()
        .ok_or(Failure::Configuration)?;
    let access_secret = profile
        .access_secret
        .as_deref()
        .ok_or(Failure::Configuration)?;
    let canonical_headers = format!(
        "content-type:{CONTENT}\nhost:{HOST_NAME}\nx-tc-action:{}\n",
        action.to_ascii_lowercase(),
    );
    let canonical = format!(
        "POST\n/\n\n{canonical_headers}\n{SIGNED_HEADERS}\n{}",
        hash(&payload)
    );
    let scope = format!("{date}/dnspod/tc3_request");
    let to_sign = format!(
        "TC3-HMAC-SHA256\n{timestamp}\n{scope}\n{}",
        hash(canonical.as_bytes())
    );
    let date_key = hmac(format!("TC3{access_secret}").as_bytes(), &date);
    let service_key = hmac(&date_key, "dnspod");
    let signing_key = hmac(&service_key, "tc3_request");
    let signature = hex(&hmac(&signing_key, &to_sign));
    let authorization = format!(
        "TC3-HMAC-SHA256 Credential={access_id}/{scope}, SignedHeaders={SIGNED_HEADERS}, Signature={signature}",
    );
    let mut request = Request::new(Method::POST, endpoint);
    request
        .headers_mut()
        .insert(CONTENT_TYPE, CONTENT.parse().unwrap());
    request
        .headers_mut()
        .insert(HOST, HOST_NAME.parse().unwrap());
    request.headers_mut().insert(
        AUTHORIZATION,
        authorization.parse().map_err(|_| Failure::Configuration)?,
    );
    request.headers_mut().insert(
        "x-tc-action",
        action.parse().map_err(|_| Failure::Configuration)?,
    );
    request
        .headers_mut()
        .insert("x-tc-timestamp", timestamp.to_string().parse().unwrap());
    request
        .headers_mut()
        .insert("x-tc-version", "2021-03-23".parse().unwrap());
    *request.body_mut() = Some(payload.into());
    Ok(request)
}

async fn call(
    service: &DdnsService,
    profile: &StoredProfile,
    action: &str,
    payload: Value,
) -> Result<Value, Failure> {
    let request = signed_request(
        service.endpoints.tencentcloud.clone(),
        profile,
        action,
        serde_json::to_vec(&payload).map_err(|_| Failure::Configuration)?,
        Utc::now().timestamp(),
    )?;
    let mut body = service.json(request).await?;
    let response = body
        .get_mut("Response")
        .filter(|value| value.is_object())
        .ok_or(Failure::Response)?;
    if response.get("Error").is_some() {
        return Err(Failure::Upstream);
    }
    Ok(response.take())
}

fn record_id(value: &Value) -> Result<u64, Failure> {
    value
        .get("RecordId")
        .and_then(Value::as_u64)
        .filter(|value| *value > 0)
        .ok_or(Failure::Response)
}

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str, Failure> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or(Failure::Response)
}

fn subdomain<'a>(domain: &'a str, zone: &str) -> Result<&'a str, Failure> {
    if domain == zone {
        Ok("@")
    } else {
        domain
            .strip_suffix(zone)
            .and_then(|value| value.strip_suffix('.'))
            .filter(|value| !value.is_empty())
            .ok_or(Failure::Configuration)
    }
}

async fn ttl(service: &DdnsService, profile: &StoredProfile, zone: &str) -> Result<u32, Failure> {
    let response = call(
        service,
        profile,
        "DescribeDomainPurview",
        json!({"Domain":zone}),
    )
    .await?;
    let minimum = response
        .get("PurviewList")
        .and_then(Value::as_array)
        .and_then(|values| {
            values
                .iter()
                .find(|value| value.get("Name").and_then(Value::as_str) == Some("记录TTL最低"))
        })
        .and_then(|value| value.get("Value"))
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<u32>().ok())
        .filter(|value| (1..=604_800).contains(value))
        .ok_or(Failure::Upstream)?;
    Ok(minimum.max(60))
}

pub(super) async fn update(
    service: &DdnsService,
    profile: &StoredProfile,
    domain: &str,
    zone: &str,
    kind: &str,
    ip: &str,
) -> Result<(), Failure> {
    let subdomain = subdomain(domain, zone)?;
    let ttl = ttl(service, profile, zone).await?;
    let base = json!({
        "Domain":zone, "SubDomain":subdomain, "RecordType":kind, "Value":ip, "TTL":ttl,
    });
    let mut offset = 0_u64;
    let mut found = false;
    loop {
        let response = call(
            service,
            profile,
            "DescribeRecordList",
            json!({
                "Domain":zone, "SubDomain":subdomain, "RecordType":kind, "ErrorOnEmpty":"no",
                "SortField":"line", "SortType":"ASC", "Offset":offset, "Limit":100,
            }),
        )
        .await?;
        let records = response
            .get("RecordList")
            .and_then(Value::as_array)
            .ok_or(Failure::Response)?;
        let total = response
            .get("RecordCountInfo")
            .and_then(|value| value.get("TotalCount"))
            .and_then(Value::as_u64)
            .ok_or(Failure::Response)?;
        for record in records {
            if !field(record, "Name")?.eq_ignore_ascii_case(subdomain)
                || field(record, "Type")? != kind
            {
                continue;
            }
            let mut update = base.clone();
            update["RecordId"] = record_id(record)?.into();
            update["RecordLine"] = field(record, "Line")?.into();
            update["RecordLineId"] = field(record, "LineId")?.into();
            update["Status"] = field(record, "Status")?.into();
            update["Remark"] = field(record, "Remark")?.into();
            match record.get("Weight") {
                Some(Value::Null) => {}
                Some(weight) => {
                    let weight = weight
                        .as_u64()
                        .filter(|weight| *weight <= 100)
                        .ok_or(Failure::Response)?;
                    update["Weight"] = weight.into();
                }
                None => return Err(Failure::Response),
            }
            record_id(&call(service, profile, "ModifyRecord", update).await?)?;
            found = true;
        }
        offset = offset
            .checked_add(records.len() as u64)
            .ok_or(Failure::Response)?;
        if records.is_empty() || offset >= total {
            break;
        }
    }
    if !found {
        let mut create = base;
        create["RecordLine"] = "默认".into();
        create["RecordLineId"] = "0".into();
        record_id(&call(service, profile, "CreateRecord", create).await?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
