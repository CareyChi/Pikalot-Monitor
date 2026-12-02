use super::super::tests::{database, profile, service, Mock, Reply};
use super::*;

fn ok(response: Value) -> Reply {
    Reply::json(json!({"Response":response}))
}

fn purview(minimum: &str) -> Reply {
    ok(json!({"PurviewList":[{"Name":"记录TTL最低","Value":minimum}]}))
}

fn record(id: u64, line: &str, weight: Value) -> Value {
    json!({
        "RecordId":id,"Name":"app","Type":"A","Line":line,"LineId":format!("line-{id}"),
        "Status":"DISABLE","Weight":weight,"Remark":format!("keep {id}"),"TTL":600,"Value":"192.0.2.9",
    })
}

#[test]
fn tc3_signature_matches_independent_fixed_timestamp_vector() {
    let profile = profile("tencentcloud");
    let body = br#"{"Domain":"example.com"}"#.to_vec();
    let request = signed_request(
        "https://dnspod.tencentcloudapi.com/".parse().unwrap(),
        &profile,
        "DescribeDomainPurview",
        body.clone(),
        1_700_000_000,
    )
    .unwrap();
    assert_eq!(
        hash(&body),
        "a29f72dc6ea1d96e576baa90b7c0dd3446f0d256c59fd3a2b97a9a275ffd2a31"
    );
    assert_eq!(request.headers()[AUTHORIZATION],
        "TC3-HMAC-SHA256 Credential=fake-id/2023-11-14/dnspod/tc3_request, SignedHeaders=content-type;host;x-tc-action, Signature=63de3619368cd75bdf32847688b32d7b446975a73845f4184dafd3178c2fb6ff");
    assert_eq!(request.headers()[CONTENT_TYPE], CONTENT);
    assert_eq!(request.headers()[HOST], HOST_NAME);
    assert_eq!(request.headers()["x-tc-action"], "DescribeDomainPurview");
    assert_eq!(request.headers()["x-tc-timestamp"], "1700000000");
    assert_eq!(request.headers()["x-tc-version"], "2021-03-23");
    assert!(!request.headers().contains_key("x-tc-region"));
    assert_eq!(request.body().unwrap().as_bytes().unwrap(), body);
    let changed = signed_request(
        "https://dnspod.tencentcloudapi.com/".parse().unwrap(),
        &profile,
        "DescribeDomainPurview",
        br#"{"Domain": "example.com"}"#.to_vec(),
        1_700_000_000,
    )
    .unwrap();
    assert_ne!(
        changed.headers()[AUTHORIZATION],
        request.headers()[AUTHORIZATION]
    );
}

#[tokio::test]
async fn dnspod_updates_all_pages_preserving_line_status_weight_and_remark() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![
        purview("300"),
        ok(json!({"RecordCountInfo":{"TotalCount":2},"RecordList":[record(1,"电信",json!(20))]})),
        ok(json!({"RecordId":1})),
        ok(json!({"RecordCountInfo":{"TotalCount":2},"RecordList":[record(2,"默认",Value::Null)]})),
        ok(json!({"RecordId":2})),
    ])
    .await;
    update(
        &service(db, &mock.url),
        &profile("tencentcloud"),
        "app.example.com",
        "example.com",
        "A",
        "192.0.2.1",
    )
    .await
    .unwrap();
    let permission = mock.next().await;
    assert_eq!(permission.headers["x-tc-action"], "DescribeDomainPurview");
    assert_eq!(permission.headers["host"], HOST_NAME);
    assert_eq!(permission.json(), json!({"Domain":"example.com"}));
    for (offset, id, line) in [(0, 1, "电信"), (1, 2, "默认")] {
        let list = mock.next().await;
        assert_eq!(list.headers["x-tc-action"], "DescribeRecordList");
        assert_eq!(
            list.json(),
            json!({
                "Domain":"example.com","SubDomain":"app","RecordType":"A","ErrorOnEmpty":"no",
                "SortField":"line","SortType":"ASC","Offset":offset,"Limit":100,
            })
        );
        let changed = mock.next().await;
        assert_eq!(changed.headers["x-tc-action"], "ModifyRecord");
        let mut expected = json!({
            "Domain":"example.com","SubDomain":"app","RecordType":"A","RecordId":id,
            "Value":"192.0.2.1","TTL":300,"RecordLine":line,"RecordLineId":format!("line-{id}"),
            "Status":"DISABLE","Remark":format!("keep {id}"),
        });
        if id == 1 {
            expected["Weight"] = 20.into();
        }
        assert_eq!(changed.json(), expected);
    }
    mock.shutdown().await;
}

#[tokio::test]
async fn dnspod_creates_missing_apex_and_nested_records_with_current_minimum_ttl() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![
        purview("1"),
        ok(json!({"RecordCountInfo":{"TotalCount":0},"RecordList":[]})),
        ok(json!({"RecordId":3})),
        purview("180"),
        ok(json!({"RecordCountInfo":{"TotalCount":0},"RecordList":[]})),
        ok(json!({"RecordId":4})),
    ])
    .await;
    let service = service(db, &mock.url);
    let profile = profile("tencentcloud");
    for (domain, subdomain, ttl) in [
        ("example.com", "@", 60),
        ("app.deep.example.com", "app.deep", 180),
    ] {
        update(
            &service,
            &profile,
            domain,
            "example.com",
            "AAAA",
            "2001:db8::1",
        )
        .await
        .unwrap();
        mock.next().await;
        assert_eq!(mock.next().await.json()["SubDomain"], subdomain);
        let created = mock.next().await;
        assert_eq!(created.headers["x-tc-action"], "CreateRecord");
        assert_eq!(
            created.json(),
            json!({
                "Domain":"example.com","SubDomain":subdomain,"RecordType":"AAAA","Value":"2001:db8::1",
                "TTL":ttl,"RecordLine":"默认","RecordLineId":"0",
            })
        );
    }
    mock.shutdown().await;
}

#[tokio::test]
async fn dnspod_invalid_ttl_business_errors_and_invalid_json_never_report_success() {
    let (_directory, db) = database().await;
    let mut mock = Mock::start(vec![
        purview("invalid"),
        ok(json!({"Error":{"Code":"AuthFailure","Message":"private-secret"}})),
        Reply::text(200, "not json"),
        purview("60"),
        ok(json!({"RecordCountInfo":{"TotalCount":0},"RecordList":[]})),
        ok(json!({"Error":{"Code":"OperationDenied","Message":"private-secret"}})),
    ])
    .await;
    let service = service(db, &mock.url);
    for expected in [
        Failure::Upstream,
        Failure::Upstream,
        Failure::Response,
        Failure::Upstream,
    ] {
        let error = update(
            &service,
            &profile("tencentcloud"),
            "example.com",
            "example.com",
            "A",
            "192.0.2.1",
        )
        .await
        .unwrap_err();
        assert_eq!(error, expected);
        assert!(!error.to_string().contains("private-secret"));
    }
    for _ in 0..6 {
        mock.next().await;
    }
    mock.shutdown().await;
}
