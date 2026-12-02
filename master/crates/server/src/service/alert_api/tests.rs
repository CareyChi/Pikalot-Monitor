use super::*;
use crate::service::{
    account::{self, Clock},
    http::{self, ClientIps, IpSource},
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::Request,
};
use pikalot_core::{
    account::hash_token,
    api_token::{self, TokenCreate},
    storage::{initialize, migrations, Database, InitOptions},
};
use serde_json::json;
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;

const NOW: i64 = 1_700_000_000_000;

struct App {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    router: Router,
}

impl App {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("alert-api.db");
        initialize(
            &path,
            &[migrations::core()],
            InitOptions {
                panel_port: 8008,
                agent_address: "localhost:8008",
                agent_tls: false,
                site_name: "fixture",
                admin_user: "admin",
                password: Some("fake-password"),
            },
        )
        .unwrap();
        let db = Arc::new(Database::open(path).unwrap());
        db.write(|tx|{
            tx.execute("INSERT INTO sessions(token_hash,user_id,csrf_token,ip,expires_at)
                VALUES(?1,1,'fake-csrf','127.0.0.1',?2)",
                (hash_token("fake-session"),NOW+3_600_000))?;
            tx.execute_batch(
                "INSERT INTO users(id,username,password_hash,role,agent_secret) VALUES(2,'legacy','fake','member','legacy-fake');
                 INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'one',2,'one'),(2,'two',1,'two');
                 INSERT INTO notification_groups(id,owner_id,name,created_at,updated_at) VALUES(1,2,'group',0,0);
                 INSERT INTO tasks(id,owner_id,name,type,command,server_ids,created_at,updated_at)
                 VALUES(1,2,'one','trigger','fake','[1]',0,0),(2,1,'two','trigger','fake','[2]',0,0);"
            )?;
            Ok(())
        }).await.unwrap();
        let clock: Clock = Arc::new(|| NOW);
        let router = http::finish(
            mount(http::routes()),
            ClientIps::new(
                vec![],
                IpSource::new(true, String::new()).unwrap(),
                IpSource::new(true, String::new()).unwrap(),
            ),
        )
        .layer(Extension(account::AuthContext::with_clock(
            db.clone(),
            clock,
        )))
        .layer(Extension(AlertChanges::default()));
        Self {
            _dir: dir,
            db,
            router,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json");
        if let Some(token) = token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        } else {
            builder = builder
                .header("cookie", "pikalot_session=fake-session")
                .header("x-csrf-token", "fake-csrf");
        }
        let mut request = builder.body(Body::from(body.to_string())).unwrap();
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
                name: "alert".into(),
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
}

fn config() -> Value {
    json!({"name":"cpu","rules":[{"type":"cpu","duration":1,"max":80,"cover":"only","servers":{"1":true}}],
        "notification_group_id":1,"failure_task_ids":[1]})
}

#[tokio::test]
async fn p5_alert_api_scopes_filter_lists_and_reject_old_new_coverage_escape() {
    let app = App::new().await;
    let wrong = app.token("pikalot:notification:read", vec![]).await;
    for (method, path) in [
        ("GET", "/api/v1/alert-rules"),
        ("POST", "/api/v1/alert-rules"),
        ("PUT", "/api/v1/alert-rules/1"),
        ("POST", "/api/v1/alert-rules/batch-delete"),
    ] {
        assert_eq!(
            app.send(method, path, Some(&wrong), Value::Null).await.0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
    let mut global = config();
    global["rules"][0]["cover"] = json!("all");
    global["rules"][0]["servers"] = json!({"1":true});
    global["rules"][0]["ignore"] = json!({"2":true});
    let (status, created) = app
        .send("POST", "/api/v1/alert-rules", None, global.clone())
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["data"]["rules"][0]["ignore"], json!({"2":true}));
    assert_eq!(created["data"]["rules"][0]["servers"], json!({"1":true}));
    let global_id = created["data"]["id"].as_i64().unwrap();
    let write = app.token("pikalot:alertrule:write", vec![1]).await;
    let (status, created) = app
        .send("POST", "/api/v1/alert-rules", Some(&write), config())
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["data"]["owner_id"], 1);
    assert_eq!(created["data"]["notification_group_id"], 1);
    assert_eq!(created["data"]["failure_task_ids"], json!([1]));
    let id = created["data"]["id"].as_i64().unwrap();
    let read = app.token("pikalot:alertrule:read", vec![1]).await;
    let (status, list) = app
        .send("GET", "/api/v1/alert-rules", Some(&read), Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"][0]["id"], id);
    assert_eq!(
        app.send("POST", "/api/v1/alert-rules", Some(&read), config())
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.send(
            "PUT",
            &format!("/api/v1/alert-rules/{global_id}"),
            Some(&write),
            config()
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.send(
            "PUT",
            &format!("/api/v1/alert-rules/{id}"),
            Some(&write),
            global
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let mut outside = config();
    outside["rules"][0]["servers"] = json!({"2":true});
    assert_eq!(
        app.send("POST", "/api/v1/alert-rules", Some(&write), outside)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let delete = app.token("pikalot:alertrule:delete", vec![1]).await;
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/alert-rules/batch-delete",
            Some(&delete),
            json!({"ids":[id,global_id]})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        app.send("GET", "/api/v1/alert-rules", Some(&read), Value::Null)
            .await
            .1["data"][0]["id"],
        id
    );
    assert_eq!(
        app.send(
            "POST",
            "/api/v1/alert-rules/batch-delete",
            Some(&delete),
            json!({"ids":[id]})
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn p5_alert_api_invalid_references_do_not_change_config_or_trigger_state() {
    let app = App::new().await;
    let write = app.token("pikalot:alertrule:write", vec![1]).await;
    let (_, created) = app
        .send("POST", "/api/v1/alert-rules", Some(&write), config())
        .await;
    let id = created["data"]["id"].as_i64().unwrap();
    app.db
        .write(move |tx| {
            alert::save_state(
                tx,
                id,
                1,
                alert::AlertState {
                    abnormal: true,
                    silence: alert::Silence {
                        last_notified_at: Some(NOW),
                        seconds: 900,
                    },
                },
            )
        })
        .await
        .unwrap();
    for (key, value) in [
        ("notification_group_id", json!(999)),
        ("failure_task_ids", json!([2])),
        ("recover_task_ids", json!([999])),
    ] {
        let mut invalid = config();
        invalid[key] = value;
        invalid["name"] = json!("must not persist");
        let (status, error) = app
            .send(
                "PUT",
                &format!("/api/v1/alert-rules/{id}"),
                Some(&write),
                invalid,
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{key}: {error}");
        assert_eq!(error["error"]["code"], "VALIDATION_FAILED");
    }
    let rows = alert::list(&app.db, pikalot_core::api_token::NodeAccess::All)
        .await
        .unwrap();
    assert_eq!(rows[0].config.name, "cpu");
    assert!(
        app.db
            .read(move |connection| alert::read_state(connection, id, 1))
            .await
            .unwrap()
            .abnormal
    );
    let (status, error) = app
        .send(
            "POST",
            "/api/v1/alert-rules",
            None,
            json!({"name":"bad","rules":[]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["fields"]["rules"], "required");
    assert_eq!(
        app.send(
            "PUT",
            &format!("/api/v1/alert-rules/{id}"),
            Some(&write),
            config()
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        app.db
            .read(move |connection| alert::read_state(connection, id, 1))
            .await
            .unwrap(),
        alert::AlertState::default()
    );
}
