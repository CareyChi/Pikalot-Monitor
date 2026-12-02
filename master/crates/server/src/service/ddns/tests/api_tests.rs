use super::*;
use crate::service::{
    account::{AuthContext, Clock},
    agent::{AgentConfig, AgentHub},
    http::{self, ClientIps, IpSource},
    server_management,
    snapshot::SnapshotStore,
};
use axum::extract::ConnectInfo;
use pikalot_core::{
    account::hash_token,
    api_token::{self, TokenCreate},
};
use std::net::SocketAddr;
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;

struct App {
    _directory: tempfile::TempDir,
    db: Arc<Database>,
    hub: AgentHub,
    router: Router,
}

impl App {
    async fn new() -> Self {
        let (directory, db) = database().await;
        db.write(|tx| {
            tx.execute(
                "INSERT INTO sessions(token_hash,user_id,csrf_token,ip,expires_at)
                VALUES(?1,1,'fixture-csrf','127.0.0.1',?2)",
                (hash_token("fixture-session"), NOW + 3_600_000),
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let auth = AuthContext::with_clock(db.clone(), clock.clone());
        let hub = AgentHub::with_config(db.clone(), AgentConfig::default(), clock);
        let router = http::finish(
            server_management::mount(api::mount(http::routes())),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(auth))
        .layer(Extension(SnapshotStore::new(db.clone(), hub.clone(), 3)))
        .layer(Extension(hub.clone()));
        Self {
            _directory: directory,
            db,
            hub,
            router,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        credential: &str,
        csrf: bool,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if credential == "session" {
            request = request.header("cookie", "pikalot_session=fixture-session");
        } else if !credential.is_empty() {
            request = request.header("authorization", format!("Bearer {credential}"));
        }
        if csrf {
            request = request.header("x-csrf-token", "fixture-csrf");
        }
        let mut request = request.body(Body::from(body.to_string())).unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo("127.0.0.1:9000".parse::<SocketAddr>().unwrap()));
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (
            status,
            if bytes.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            },
        )
    }

    async fn token(&self, scope: &str, ids: Vec<i64>) -> String {
        api_token::create(
            &self.db,
            1,
            TokenCreate {
                name: "DDNS fixture".into(),
                scopes: vec![scope.into()],
                server_ids: ids,
                expires_in_days: 1,
            },
            NOW,
        )
        .await
        .unwrap()
        .token
    }

    async fn shutdown(self) {
        self.hub.shutdown().await;
    }
}

fn input() -> Value {
    json!({"name":"fixture","provider":"cloudflare","domains":["App.Example.com."],"access_secret":"private-fixture"})
}

#[tokio::test]
async fn api49_defaults_redact_secrets_preserve_omission_and_remove_node_references() {
    let app = App::new().await;
    let (status, created) = app
        .send("POST", "/api/v1/ddns", "session", true, input())
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let saved = &created["data"];
    assert_eq!(saved["domains"], json!(["app.example.com"]));
    assert_eq!(saved["has_access_secret"], true);
    assert!(saved.get("access_secret").is_none());
    assert_eq!(saved["max_retries"], 3);
    assert_eq!(saved["enable_ipv4"], true);
    assert_eq!(saved["enable_ipv6"], false);
    assert!(saved["webhook_url"].is_null());
    assert!(!created.to_string().contains("private-fixture"));
    let id = saved["id"].as_i64().unwrap();
    let path = format!("/api/v1/ddns/{id}");
    let mut changed = input();
    changed.as_object_mut().unwrap().remove("access_secret");
    changed["name"] = "renamed".into();
    let (status, updated) = app
        .send("PUT", &path, "session", true, changed.clone())
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["data"]["has_access_secret"], true);
    assert_eq!(updated["data"]["owner_id"], 1);
    changed["access_secret"] = "".into();
    let (status, error) = app.send("PUT", &path, "session", true, changed).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["fields"]["access_secret"], "required");
    let (status, listed) = app
        .send("GET", "/api/v1/ddns", "session", false, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["data"][0], updated["data"]);
    let patch = json!({"enable_ddns":true,"ddns_profile_ids":[id],
        "ddns_domain_override":{id.to_string():["Node.Example.com."]}});
    let (status, node) = app
        .send("PATCH", "/api/v1/servers/1", "session", true, patch)
        .await;
    assert_eq!(status, StatusCode::OK, "{node}");
    assert_eq!(
        node["data"]["ddns_domain_override"][id.to_string()][0],
        "node.example.com"
    );
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/ddns/batch-delete",
            "session",
            true,
            json!({"ids":[id,id]})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let node =
        serde_json::to_value(node_management::get(&app.db, 1).await.unwrap().unwrap()).unwrap();
    assert_eq!(node["ddns_profile_ids"], json!([]));
    assert_eq!(node["ddns_domain_override"], json!({}));
    assert_eq!(
        app.send("PUT", &path, "session", true, input()).await.0,
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

#[tokio::test]
async fn api49_and_node_ddns_patch_enforce_scopes_csrf_and_node_subsets() {
    let app = App::new().await;
    let wrong = app.token("pikalot:server:read", vec![]).await;
    for (method, path) in [
        ("GET", "/api/v1/ddns"),
        ("POST", "/api/v1/ddns"),
        ("PUT", "/api/v1/ddns/1"),
        ("POST", "/api/v1/ddns/batch-delete"),
    ] {
        assert_eq!(
            app.send(method, path, &wrong, false, Value::Null).await.0,
            StatusCode::FORBIDDEN
        );
    }
    for method in ["POST", "PUT"] {
        let path = if method == "POST" {
            "/api/v1/ddns"
        } else {
            "/api/v1/ddns/1"
        };
        assert_eq!(
            app.send(method, path, "session", false, input()).await.0,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/ddns/batch-delete",
            "session",
            false,
            json!({"ids":[1]})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let write = app.token("pikalot:ddns:write", vec![1]).await;
    let (status, created) = app
        .send("POST", "/api/v1/ddns", &write, false, input())
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = created["data"]["id"].as_i64().unwrap();
    assert_eq!(
        app.send("GET", "/api/v1/ddns", &write, false, Value::Null)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let read = app.token("pikalot:ddns:read", vec![1]).await;
    assert_eq!(
        app.send("GET", "/api/v1/ddns", &read, false, Value::Null)
            .await
            .1["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let node = app.token("pikalot:server:write", vec![1]).await;
    let patch = json!({"enable_ddns":true,"ddns_profile_ids":[id]});
    assert_eq!(
        app.send("PATCH", "/api/v1/servers/1", &node, false, patch.clone())
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        app.send("PATCH", "/api/v1/servers/2", &node, false, patch)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/ddns/batch-delete",
            &write,
            false,
            json!({"ids":[id]})
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let delete = app.token("pikalot:ddns:delete", vec![1]).await;
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/ddns/batch-delete",
            &delete,
            false,
            json!({"ids":[id]})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        app.send("GET", "/api/v1/ddns", "", false, Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    app.shutdown().await;
}

#[tokio::test]
async fn api49_rejects_invalid_fields_and_webhook_protocols_without_saving() {
    let app = App::new().await;
    let (status, error) = app
        .send(
            "POST",
            "/api/v1/ddns",
            "session",
            true,
            json!({
                "name":null,"provider":1,"domains":"example.com","access_secret":null,
                "max_retries":1.5,"enable_ipv4":1,"webhook_headers":{},
            }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    for key in [
        "name",
        "provider",
        "domains",
        "access_secret",
        "max_retries",
        "enable_ipv4",
        "webhook_headers",
    ] {
        assert_eq!(error["error"]["fields"][key], "invalid", "{key}");
    }
    assert_eq!(
        app.send("POST", "/api/v1/ddns", "session", true, json!([]))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    for url in ["file:///fixture", "ftp://example.com", "http://[bad"] {
        let (status, error) = app.send("POST", "/api/v1/ddns", "session", true, json!({
            "name":"webhook","provider":"webhook","domains":["example.com"],"webhook_url":url,
        })).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{url}: {error}");
        assert_eq!(error["error"]["fields"]["webhook_url"], "invalid");
    }
    for invalid in [json!({"ids":[]}), json!({"ids":[0]}), json!({"ids":"1"})] {
        assert_eq!(
            app.send(
                "POST",
                "/api/v1/ddns/batch-delete",
                "session",
                true,
                invalid
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert!(ddns::list(&app.db).await.unwrap().is_empty());
    let (status, saved) = app.send("POST", "/api/v1/ddns", "session", true, json!({
        "name":"nullable","provider":"webhook","domains":["example.com"],"webhook_url":"http://127.0.0.1:9/?ip=#IP#",
        "webhook_method":null,"webhook_content_type":null,"webhook_headers":null,"webhook_body":null,"access_id":null,
    })).await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    for key in [
        "webhook_method",
        "webhook_content_type",
        "webhook_headers",
        "webhook_body",
        "access_id",
    ] {
        assert!(saved["data"][key].is_null());
    }
    app.shutdown().await;
}

#[tokio::test]
async fn node_ddns_invalid_references_rollback_all_fields_and_missing_node_stays_404() {
    let app = App::new().await;
    let (_, created) = app
        .send("POST", "/api/v1/ddns", "session", true, input())
        .await;
    let id = created["data"]["id"].as_i64().unwrap();
    for (field, patch) in [
        (
            "ddns_profile_ids",
            json!({"name":"must rollback","ddns_profile_ids":[999]}),
        ),
        (
            "ddns_domain_override",
            json!({"name":"must rollback","ddns_profile_ids":[id],"ddns_domain_override":{"999":["example.com"]}}),
        ),
        (
            "ddns_domain_override",
            json!({"name":"must rollback","ddns_profile_ids":[id],"ddns_domain_override":{id.to_string():["bad..example.com"]}}),
        ),
    ] {
        let (status, error) = app
            .send("PATCH", "/api/v1/servers/1", "session", true, patch)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(error["error"]["fields"][field].is_string());
        assert_eq!(
            serde_json::to_value(node_management::get(&app.db, 1).await.unwrap().unwrap()).unwrap()
                ["name"],
            "fixture"
        );
    }
    assert_eq!(
        app.send(
            "PATCH",
            "/api/v1/servers/999",
            "session",
            true,
            json!({"ddns_profile_ids":[999]})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    app.shutdown().await;
}

fn webhook_secret_host() -> Value {
    json!({
        "name":"secret host",
        "provider":"webhook",
        "domains":["app.example"],
        "webhook_url":"http://#ACCESS_SECRET#:9/",
        "access_secret":"127.0.0.1"
    })
}

#[tokio::test]
async fn api49_webhook_replace_validates_with_retained_secret() {
    let app = App::new().await;
    let (status, created) = app
        .send(
            "POST",
            "/api/v1/ddns",
            "session",
            true,
            webhook_secret_host(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["data"]["id"].as_i64().unwrap();
    let path = format!("/api/v1/ddns/{id}");
    let mut changed = webhook_secret_host();
    changed.as_object_mut().unwrap().remove("access_secret");
    changed["name"] = "renamed webhook".into();
    let (status, updated) = app.send("PUT", &path, "session", true, changed).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["data"]["name"], "renamed webhook");
    assert_eq!(updated["data"]["has_access_secret"], true);
    assert!(updated["data"].get("access_secret").is_none());
    let secret = app
        .db
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT access_secret FROM ddns_profiles WHERE id=?1",
                [id],
                |row| row.get::<_, String>(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(secret, "127.0.0.1");
    let (status, listed) = app
        .send("GET", "/api/v1/ddns", "session", false, Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["data"][0], updated["data"]);
    app.shutdown().await;
}

#[tokio::test]
async fn api49_invalid_webhook_secret_clear_or_replacement_rolls_back_all_fields() {
    let app = App::new().await;
    let (status, created) = app
        .send(
            "POST",
            "/api/v1/ddns",
            "session",
            true,
            webhook_secret_host(),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["data"]["id"].as_i64().unwrap();
    let path = format!("/api/v1/ddns/{id}");
    for secret in ["", "bad host"] {
        let mut changed = webhook_secret_host();
        changed["name"] = "must not save".into();
        changed["domains"] = json!(["other.example"]);
        changed["access_secret"] = secret.into();
        let (status, error) = app.send("PUT", &path, "session", true, changed).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
        assert_eq!(error["error"]["fields"]["webhook_url"], "invalid");
        let (status, listed) = app
            .send("GET", "/api/v1/ddns", "session", false, Value::Null)
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(listed["data"], json!([created["data"].clone()]));
        let retained = app
            .db
            .read(move |connection| {
                Ok(connection.query_row(
                    "SELECT access_secret FROM ddns_profiles WHERE id=?1",
                    [id],
                    |row| row.get::<_, String>(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(retained, "127.0.0.1");
    }
    let mut missing = webhook_secret_host();
    missing.as_object_mut().unwrap().remove("access_secret");
    let (status, error) = app
        .send("POST", "/api/v1/ddns", "session", true, missing)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error["error"]["fields"]["webhook_url"], "invalid");
    let count = app
        .db
        .read(|connection| {
            Ok(
                connection.query_row("SELECT count(*) FROM ddns_profiles", [], |row| {
                    row.get::<_, i64>(0)
                })?,
            )
        })
        .await
        .unwrap();
    assert_eq!(count, 1);
    app.shutdown().await;
}
