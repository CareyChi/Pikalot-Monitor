use super::*;
use crate::service::{
    agent::AgentHub,
    data,
    http::{self, ClientIps, IpSource},
    realtime,
};
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::Request,
};
use pikalot_core::{
    account::{login, CreatedSession},
    storage::{initialize, InitOptions},
};
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;

struct Fixture {
    dir: tempfile::TempDir,
    database: Arc<Database>,
    app: Router,
    admin: CreatedSession,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        initialize(
            &path,
            &extensions::migration_groups(),
            InitOptions {
                panel_port: 8008,
                agent_address: "example.com:8008",
                agent_tls: false,
                site_name: "测试",
                admin_user: "admin",
                password: Some("test-password"),
            },
        )
        .unwrap();
        let database = Arc::new(Database::open(path).unwrap());
        database.write(|tx| {
            tx.execute(
                "INSERT INTO users (username, password_hash, role, agent_secret)
                 SELECT 'member', password_hash, 'member', 'test-member-secret' FROM users WHERE id = 1",
                [],
            )?;
            Ok(())
        }).await.unwrap();
        let admin = login(&database, "admin", "test-password", "127.0.0.1", 1000)
            .await
            .unwrap();
        assert!(
            login(&database, "member", "test-password", "127.0.0.1", 1000)
                .await
                .is_err()
        );
        let snapshot = SnapshotStore::new(database.clone(), AgentHub::new(database.clone()), 3);
        snapshot.refresh_once().await.unwrap();
        let ips = ClientIps::new(
            vec![],
            IpSource::new(true, String::new()).unwrap(),
            IpSource::new(true, String::new()).unwrap(),
        );
        let app = http::finish(
            mount(data::mount(realtime::mount(extensions::mount(
                http::routes(),
            )))),
            ips,
        )
        .layer(Extension(AuthContext::with_clock(
            database.clone(),
            Arc::new(|| 1000),
        )))
        .layer(Extension(Arc::new(
            super::super::ext_traffic::TrafficRecorder::load_from_db(&database)
                .await
                .unwrap(),
        )))
        .layer(Extension(snapshot));
        Self {
            dir,
            database,
            app,
            admin,
        }
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Value,
        session: Option<&CreatedSession>,
    ) -> Response {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(session) = session {
            request = request
                .header(header::COOKIE, format!("pikalot_session={}", session.token))
                .header("x-csrf-token", &session.session.csrf_token);
        }
        self.app
            .clone()
            .oneshot(request.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap()
    }

    async fn get(&self, path: &str, session: Option<&CreatedSession>) -> Value {
        let response = self.request("GET", path, Value::Null, session).await;
        assert_eq!(response.status(), StatusCode::OK);
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap()).unwrap()
    }

    async fn public_meta(&self) -> Value {
        let live = self.get("/data/v1/live.json", None).await;
        self.get(
            &format!("/data/v1/meta/{}.json", live["meta"].as_str().unwrap()),
            Some(&self.admin),
        )
        .await
    }

    async fn install(&self, id: &str, sdk_version: &str, requires: &[&str]) -> PathBuf {
        let manifest = json!({
            "id": id, "name": "示例主题", "version": "1.0.0", "author": "示例作者",
            "sdkVersion": sdk_version, "requires": requires, "optional": [],
            "settingsSchema": [
                {"key":"enabled","label":"启用","type":"boolean","default":true},
                {"key":"rows","label":"列表","type":"list","default":[],"fields":[
                    {"key":"label","label":"名称","type":"text","default":"默认"},
                    {"key":"visible","label":"显示","type":"boolean","default":true}
                ]}
            ]
        })
        .to_string();
        let dir = self
            .dir
            .path()
            .join("themes")
            .join(id)
            .join("1.0.0-abcdef01");
        fs::create_dir_all(dir.join("assets")).unwrap();
        fs::write(dir.join("theme.json"), &manifest).unwrap();
        fs::write(dir.join("index.js"), "export {};").unwrap();
        fs::write(dir.join("style.css"), ".pk-theme {}").unwrap();
        fs::write(dir.join("settings.json"), "{}").unwrap();
        let record = ThemeRecord {
            id: id.into(),
            version: "1.0.0".into(),
            revision: "1.0.0-abcdef01".into(),
            manifest,
            settings: json!({"rows":[{"label":"自定义","obsolete":42}],"obsolete":true})
                .as_object()
                .cloned(),
            builtin: false,
        };
        self.database
            .write(move |tx| theme::upsert_theme(tx, &record))
            .await
            .unwrap();
        dir
    }
}

#[tokio::test]
async fn theme_api_enforces_permissions_and_updates_meta_and_extensions() {
    let fixture = Fixture::new().await;
    let dir = fixture.install("custom", "1.2", &["traffic"]).await;
    fixture.install("wrong-sdk", "2.0", &[]).await;
    fixture
        .database
        .write(|tx| {
            pikalot_ext_traffic::set_enabled(tx, false)?;
            Ok(())
        })
        .await
        .unwrap();
    const LIST: &str = "/api/v1/themes";
    const FALLBACK: &str = "/api/v1/themes/fallback";
    const ACTIVATE: &str = "/api/v1/themes/custom/activate";
    for (method, path) in [("GET", LIST), ("PUT", FALLBACK), ("POST", ACTIVATE)] {
        for (session, expected) in [(None, StatusCode::UNAUTHORIZED)] {
            assert_eq!(
                fixture
                    .request(method, path, json!({"enabled": true}), session)
                    .await
                    .status(),
                expected
            );
        }
    }
    let entries = fixture.get(LIST, Some(&fixture.admin)).await;
    let entries = entries["data"].as_array().unwrap();
    let default = entries
        .iter()
        .find(|entry| entry["id"] == "default")
        .unwrap();
    assert_eq!(default["builtin"], true);
    assert_eq!(default["official"], true);
    assert_eq!(default["active"], true);
    assert_eq!(default["assets_base"], Value::Null);
    assert_eq!(default["load_error"], Value::Null);
    let custom = entries
        .iter()
        .find(|entry| entry["id"] == "custom")
        .unwrap();
    assert_eq!(custom["official"], false);
    assert_eq!(custom["missing_extensions"], json!(["traffic"]));
    assert_eq!(custom["settings_schema"][1]["fields"][0]["label"], "名称");
    for (path, expected) in [
        (ACTIVATE, StatusCode::CONFLICT),
        ("/api/v1/themes/wrong-sdk/activate", StatusCode::CONFLICT),
        ("/api/v1/themes/missing/activate", StatusCode::NOT_FOUND),
    ] {
        assert_eq!(
            fixture
                .request("POST", path, Value::Null, Some(&fixture.admin))
                .await
                .status(),
            expected
        );
    }
    assert_eq!(
        fixture
            .request(
                "PUT",
                FALLBACK,
                json!({"enabled":"yes"}),
                Some(&fixture.admin)
            )
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    for module in ["traffic", "netcard"] {
        let path = format!("/api/v1/ext/{module}/module");
        assert_eq!(
            fixture
                .request("PUT", &path, json!({"enabled":true}), Some(&fixture.admin))
                .await
                .status(),
            StatusCode::OK
        );
    }
    assert_eq!(
        fixture.public_meta().await["extensions"],
        json!(["traffic", "netcard"])
    );
    fs::remove_file(dir.join("style.css")).unwrap();
    assert_eq!(
        fixture
            .request("POST", ACTIVATE, Value::Null, Some(&fixture.admin))
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let public = fixture.public_meta().await;
    assert_eq!(public["theme"]["id"], "custom");
    assert_eq!(
        public["theme"]["assets_base"],
        "/themes/custom/1.0.0-abcdef01"
    );
    assert_eq!(
        public["theme"]["settings"],
        json!({"enabled":true,"rows":[{"label":"自定义","visible":true}]})
    );
    assert_eq!(public["extensions"], json!(["traffic"]));
    assert!(public["theme"].get("load_error").is_none());
    let info = fixture
        .get("/api/v1/ext/netcard/module", Some(&fixture.admin))
        .await;
    assert_eq!(info["data"], json!({"enabled":true,"used_by_theme":false}));
    assert_eq!(
        fixture
            .request(
                "PUT",
                "/api/v1/ext/traffic/module",
                json!({"enabled":false}),
                Some(&fixture.admin)
            )
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let admin = fixture.get("/api/v1/meta", Some(&fixture.admin)).await;
    assert_eq!(
        admin["data"]["theme"]["load_error"],
        "主题文件缺失：style.css"
    );
    assert_eq!(admin["data"]["extensions"], public["extensions"]);

    assert_eq!(
        fixture
            .request(
                "PUT",
                FALLBACK,
                json!({"enabled":true}),
                Some(&fixture.admin)
            )
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        fixture.public_meta().await["theme"]["fallback_enabled"],
        true
    );

    fs::write(dir.join("theme.json"), "{").unwrap();
    let admin = fixture.get("/api/v1/meta", Some(&fixture.admin)).await;
    assert_eq!(admin["data"]["theme"]["load_error"], "主题清单损坏");
}

#[tokio::test]
async fn guest_assets_are_immutable_and_confined_to_the_installed_revision() {
    let fixture = Fixture::new().await;
    let dir = fixture.install("custom", "1.0", &[]).await;
    fs::write(dir.join("assets/logo.svg"), "<svg/>").unwrap();
    let response = fixture
        .request(
            "GET",
            "/themes/custom/1.0.0-abcdef01/assets/logo.svg",
            Value::Null,
            None,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "image/svg+xml");
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "public, max-age=31536000, immutable"
    );
    assert_eq!(to_bytes(response.into_body(), 100).await.unwrap(), "<svg/>");
    for path in [
        "/themes/custom/1.0.0-abcdef01/absent.js",
        "/themes/custom/1.0.0-abcdef01/assets",
        "/themes/custom/1.0.0-abcdef01/theme.json",
        "/themes/custom/1.0.0-abcdef01/settings.json",
        "/themes/custom/1.0.0-abcdef01/assets/../index.js",
        "/themes/custom/1.0.0-abcdef01/assets/%2e%2e/index.js",
        "/themes/custom/1.0.0-abcdef01/%2Findex.js",
        "/themes/custom/1.0.0-abcdef01/C:%5Cindex.js",
        "/themes/custom/1.0.0-00000000/index.js",
        "/themes/missing/1.0.0-abcdef01/index.js",
        "/themes/default/0.1.0/index.js",
    ] {
        assert_eq!(
            fixture
                .request("GET", path, Value::Null, None)
                .await
                .status(),
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    #[cfg(unix)]
    {
        let outside = fixture.dir.path().join("outside.js");
        fs::write(&outside, "private").unwrap();
        std::os::unix::fs::symlink(outside, dir.join("assets/link.js")).unwrap();
        assert_eq!(
            fixture
                .request(
                    "GET",
                    "/themes/custom/1.0.0-abcdef01/assets/link.js",
                    Value::Null,
                    None
                )
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
}

#[tokio::test]
async fn settings_replace_reset_and_refresh_public_meta() {
    let fixture = Fixture::new().await;
    let path = "/api/v1/themes/default/settings";
    let admin = Some(&fixture.admin);
    assert_eq!(
        fixture.get(path, admin).await["data"]["values"]["cardRadius"],
        16
    );
    let response = fixture
        .request(
            "PUT",
            path,
            json!({"values":{
                "cardRadius": 32, "lightPrimary": "#aBc123", "unknown": true,
            }}),
            admin,
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let values = fixture.get(path, admin).await["data"]["values"].clone();
    assert!(values.get("unknown").is_none());
    assert_eq!(values["cardRadius"], 32);
    assert_eq!(fixture.public_meta().await["theme"]["settings"], values);
    let invalid = fixture
        .request(
            "PUT",
            path,
            json!({"values":{
                "cardRadius": 33, "cardBlocks": [{"block":"unknown","visible":17}],
            }}),
            admin,
        )
        .await;
    assert_eq!(invalid.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value =
        serde_json::from_slice(&to_bytes(invalid.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(
        body["error"]["fields"],
        json!({"cardBlocks.0.block":"invalid","cardBlocks.0.visible":"invalid"})
    );
    assert_eq!(fixture.get(path, admin).await["data"]["values"], values);
    let response = fixture
        .request("POST", &format!("{path}/reset"), Value::Null, admin)
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        fixture.public_meta().await["theme"]["settings"]["cardRadius"],
        16
    );
    assert_eq!(
        fixture
            .request(
                "POST",
                "/api/v1/themes/missing/settings/reset",
                Value::Null,
                admin
            )
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[test]
fn builtin_validation_reports_business_constraint_paths() {
    let record = theme::builtin_theme();
    let manifest = parse_manifest(&record, &record.manifest).unwrap();
    let defaults = theme::settings_with_defaults(&manifest.settings_schema, None);
    assert_eq!(
        settings::validated_values(&manifest, true, &Map::new()).unwrap(),
        defaults
    );
    let cases: &[(&str, Value, &[&str])] = &[
        ("cardBlocks", json!([{}, {}, {}]), &["cardBlocks"]),
        ("cardRadius", json!(-1), &["cardRadius"]),
        ("cardRadius", json!(33), &["cardRadius"]),
        ("latencyTiers", json!([]), &["latencyTiers"]),
        (
            "latencyTiers",
            json!([
                {"id":"","preset":"other","keywords":"x","regions":"XYZ","name":"x"},
                {"id":"same","preset":"custom"},
                {"id":"same","preset":"other"},
            ]),
            &[
                "latencyTiers.0.id",
                "latencyTiers.0.preset",
                "latencyTiers.0.keywords",
                "latencyTiers.0.regions",
                "latencyTiers.0.name",
                "latencyTiers.1.name",
                "latencyTiers.1.keywords",
                "latencyTiers.2.preset",
                "latencyTiers.2.id",
            ],
        ),
        (
            "latencyBounds",
            json!([
                {"tier":"missing","value":-1},{"tier":"hk","value":8},{"tier":"hk","value":8}
            ]),
            &[
                "latencyBounds.0.tier",
                "latencyBounds.0.value",
                "latencyBounds.2.value",
            ],
        ),
        (
            "lossBounds",
            json!([{"value":-1},{"value":101},{"value":5},{"value":5}]),
            &[
                "lossBounds.0.value",
                "lossBounds.1.value",
                "lossBounds.2.value",
                "lossBounds.3.value",
            ],
        ),
        ("darkPrimary", json!("#11223g"), &["darkPrimary"]),
    ];
    for (key, value, expected) in cases {
        let input = Map::from_iter([(key.to_string(), value.clone())]);
        let errors = settings::validated_values(&manifest, true, &input).unwrap_err();
        for field in *expected {
            assert_eq!(
                errors.get(*field).map(String::as_str),
                Some("invalid"),
                "{errors:?}"
            );
        }
        if *key != "darkPrimary" {
            assert!(settings::validated_values(&manifest, false, &input).is_ok());
        }
    }
}

fn package_manifest(version: &str) -> Value {
    json!({
        "id":"sample", "version":version, "name":"示例", "author":"测试",
        "sdkVersion":"1.0", "requires":[], "optional":[],
        "settingsSchema":[{"key":"cardRadius","label":"数字","type":"number","default":3}]
    })
}

fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::{Cursor, Write};
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in files {
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn tar_bytes(files: &[(&str, &[u8])], special: Option<tar::EntryType>) -> Vec<u8> {
    let mut writer = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for (path, bytes) in files {
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        writer.append_data(&mut header, path, *bytes).unwrap();
    }
    if let Some(kind) = special {
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_entry_type(kind);
        header.set_size(0);
        if kind.is_symlink() || kind.is_hard_link() {
            header.set_link_name("index.js").unwrap();
        }
        writer.append_data(&mut header, "special", &[][..]).unwrap();
    }
    writer.into_inner().unwrap().finish().unwrap()
}

impl Fixture {
    async fn upload_package(&self, name: &str, bytes: &[u8]) -> Response {
        let mut body = format!("--fixture\r\nContent-Disposition: form-data; name=\"package\"; filename=\"{name}\"\r\n\r\n").into_bytes();
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n--fixture--\r\n");
        self.app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/themes/import")
                    .extension(ConnectInfo("127.0.0.1:5000".parse::<SocketAddr>().unwrap()))
                    .header(
                        header::CONTENT_TYPE,
                        "multipart/form-data; boundary=fixture",
                    )
                    .header(
                        header::COOKIE,
                        format!("pikalot_session={}", self.admin.token),
                    )
                    .header("x-csrf-token", &self.admin.session.csrf_token)
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    async fn confirm_package(&self, metadata: &Value, import_settings: bool) -> Response {
        let id = metadata["import_id"].as_str().unwrap();
        self.request(
            "POST",
            &format!("/api/v1/themes/import/{id}/confirm"),
            json!({"import_settings":import_settings}),
            Some(&self.admin),
        )
        .await
    }
}

async fn response_data(response: Response) -> Value {
    let status = response.status();
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
    serde_json::from_slice::<Value>(&body).unwrap()["data"].clone()
}

#[tokio::test]
async fn package_round_trip_overwrite_settings_and_delete() {
    let fixture = Fixture::new().await;
    let manifest = package_manifest("1.0").to_string();
    let bytes = zip_bytes(&[
        ("theme.json", manifest.as_bytes()),
        ("index.js", b"one"),
        ("style.css", b""),
        ("settings.json", br#"{"cardRadius":80,"unknown":true}"#),
    ]);
    let staged = response_data(fixture.upload_package("sample.zip", &bytes).await).await;
    assert_eq!(staged["installed_version"], Value::Null);
    assert_eq!(staged["has_settings"], true);
    let data_dir = fixture.dir.path();
    let import_id = staged["import_id"].as_str().unwrap();
    let temporary = data_dir.join(package::IMPORT_DIRECTORY).join(import_id);
    assert!(temporary.join("package/theme.json").is_file());
    assert!(temporary.join("settings.json").is_file());
    assert!(!data_dir.join(import_id).exists());
    let stored = fixture
        .database
        .read(|conn| theme::read_theme(conn, "sample"))
        .await
        .unwrap();
    assert!(stored.is_none());
    let result = response_data(fixture.confirm_package(&staged, true).await).await;
    assert_eq!(
        result,
        json!({"id":"sample","settings_imported":true,"settings_error":null})
    );
    assert_eq!(
        fixture.confirm_package(&staged, true).await.status(),
        StatusCode::NOT_FOUND
    );

    let admin = Some(&fixture.admin);
    assert_eq!(
        fixture
            .request("POST", "/api/v1/themes/sample/activate", Value::Null, admin)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let before = fixture.public_meta().await["theme"].clone();
    assert_eq!(before["settings"], json!({"cardRadius":80}));
    let revision_dir = fixture.dir.path().join(
        before["assets_base"]
            .as_str()
            .unwrap()
            .trim_start_matches('/'),
    );
    assert!(!revision_dir.join("settings.json").exists());

    let manifest = package_manifest("2.0").to_string();
    let bytes = tar_bytes(
        &[
            ("sample/theme.json", manifest.as_bytes()),
            ("sample/index.js", b"two"),
            ("sample/style.css", b""),
            ("sample/settings.json", br#"{"cardRadius":false}"#),
        ],
        None,
    );
    let staged = response_data(fixture.upload_package("sample.tar.gz", &bytes).await).await;
    assert_eq!(staged["installed_version"], "1.0");
    assert_eq!(staged["new_version"], "2.0");
    let result = response_data(fixture.confirm_package(&staged, true).await).await;
    assert_eq!(result["settings_imported"], false);
    assert!(result["settings_error"]
        .as_str()
        .unwrap()
        .contains("cardRadius"));
    assert!(!revision_dir.exists());
    let current = fixture.public_meta().await["theme"].clone();
    assert_ne!(before["assets_base"], current["assets_base"]);
    assert_eq!(current["settings"], before["settings"]);
    assert_eq!(
        fixture
            .request("DELETE", "/api/v1/themes/sample", Value::Null, admin)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        fixture
            .request("DELETE", "/api/v1/themes/default", Value::Null, admin)
            .await
            .status(),
        StatusCode::CONFLICT
    );

    let exported = fixture
        .request(
            "GET",
            "/api/v1/themes/sample/export?include_settings=true",
            Value::Null,
            admin,
        )
        .await;
    assert_eq!(exported.status(), StatusCode::OK);
    assert_eq!(exported.headers()[header::CONTENT_TYPE], "application/zip");
    let body = to_bytes(exported.into_body(), 1024 * 1024).await.unwrap();
    let staged = response_data(fixture.upload_package("sample.zip", &body).await).await;
    assert_eq!(staged["has_settings"], true);
    assert_eq!(
        response_data(fixture.confirm_package(&staged, false).await).await["settings_imported"],
        false
    );
    assert_eq!(
        fixture.public_meta().await["theme"]["assets_base"],
        current["assets_base"]
    );
    assert_eq!(
        fixture
            .request(
                "POST",
                "/api/v1/themes/default/activate",
                Value::Null,
                admin
            )
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        fixture
            .request("DELETE", "/api/v1/themes/sample", Value::Null, admin)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    assert!(!fixture.dir.path().join("themes/sample").exists());
    assert_eq!(
        fixture
            .request("GET", "/api/v1/themes/sample/settings", Value::Null, admin)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn builtin_export_import_only_changes_settings() {
    let fixture = Fixture::new().await;
    let admin = Some(&fixture.admin);
    let export_url = "/api/v1/themes/default/export";
    let excluded = fixture.request("GET", export_url, Value::Null, admin).await;
    let body = to_bytes(excluded.into_body(), 1024 * 1024).await.unwrap();
    let staged = response_data(fixture.upload_package("default.zip", &body).await).await;
    assert_eq!(staged["builtin"], true);
    assert_eq!(staged["has_settings"], false);
    assert_eq!(
        fixture.confirm_package(&staged, true).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let path = "/api/v1/themes/default/settings";
    response_data(
        fixture
            .request("PUT", path, json!({"values":{"cardRadius":23}}), admin)
            .await,
    )
    .await;
    let exported = fixture
        .request(
            "GET",
            &format!("{export_url}?include_settings=true"),
            Value::Null,
            admin,
        )
        .await;
    let body = to_bytes(exported.into_body(), 1024 * 1024).await.unwrap();
    let staged = response_data(fixture.upload_package("default.zip", &body).await).await;
    assert_eq!(staged["has_settings"], true);
    let before = fixture.public_meta().await["theme"].clone();
    response_data(
        fixture
            .request("POST", &format!("{path}/reset"), Value::Null, admin)
            .await,
    )
    .await;
    assert_eq!(
        response_data(fixture.confirm_package(&staged, true).await).await["settings_imported"],
        true
    );
    assert_eq!(fixture.public_meta().await["theme"], before);
    assert!(!fixture.dir.path().join("themes/default").exists());
}

#[tokio::test]
async fn invalid_packages_are_rejected_without_staging_residue() {
    let fixture = Fixture::new().await;
    let valid = package_manifest("1.0");
    let manifest = valid.to_string();
    let base = [
        ("theme.json", manifest.as_bytes()),
        ("index.js", &b"js"[..]),
        ("style.css", &b""[..]),
    ];
    let zip = zip_bytes(&base);
    let tar = tar_bytes(&base, None);
    for (name, content) in [("sample.zip", &tar), ("sample.tar.gz", &zip)] {
        assert_eq!(
            fixture.upload_package(name, content).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    for path in [
        "../outside",
        "/absolute",
        "C:/absolute",
        "assets/../../outside",
        "assets\\outside",
    ] {
        let mut files = base.to_vec();
        files.push((path, b"x"));
        assert_eq!(
            fixture
                .upload_package("sample.zip", &zip_bytes(&files))
                .await
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    for kind in [
        tar::EntryType::Symlink,
        tar::EntryType::Link,
        tar::EntryType::Fifo,
    ] {
        assert_eq!(
            fixture
                .upload_package("sample.tar.gz", &tar_bytes(&base, Some(kind)))
                .await
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let mut encrypted = zip.clone();
    let central = zip::ZipArchive::new(std::io::Cursor::new(&zip))
        .unwrap()
        .central_directory_start() as usize;
    encrypted[6] |= 1;
    encrypted[central + 8] |= 1;
    assert_eq!(
        fixture
            .upload_package("encrypted.zip", &encrypted)
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    for missing in ["sdkVersion", "author", "requires"] {
        let mut invalid = valid.clone();
        invalid.as_object_mut().unwrap().remove(missing);
        let manifest = invalid.to_string();
        let bytes = zip_bytes(&[("theme.json", manifest.as_bytes()), base[1], base[2]]);
        assert_eq!(
            fixture.upload_package("sample.zip", &bytes).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let mut invalid = valid;
    invalid["settingsSchema"][0] =
        json!({"key":"choice","label":"选择","type":"enum","default":"a","options":["a","a"]});
    let manifest = invalid.to_string();
    let bytes = zip_bytes(&[("theme.json", manifest.as_bytes()), base[1], base[2]]);
    assert_eq!(
        fixture.upload_package("sample.zip", &bytes).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    let too_large = vec![0; PACKAGE_SIZE_LIMIT + 1];
    assert_eq!(
        fixture
            .upload_package("sample.zip", &too_large)
            .await
            .status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let huge_file = vec![0; 50_000_001];
    let mut files = base.to_vec();
    files.push(("assets/oversized", &huge_file));
    for (name, bytes) in [
        ("sample.zip", zip_bytes(&files)),
        ("sample.tar.gz", tar_bytes(&files, None)),
    ] {
        assert_eq!(
            fixture.upload_package(name, &bytes).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let imports = fixture.dir.path().join(package::IMPORT_DIRECTORY);
    assert!(fs::read_dir(imports).unwrap().next().is_none());
}

#[tokio::test]
async fn startup_removes_only_staged_theme_imports() {
    let data = tempfile::tempdir().unwrap();
    let imports = data.path().join(package::IMPORT_DIRECTORY);
    let staged = imports.join("interrupted/package");
    let installed = data.path().join("themes/sample/1.0-12345678");
    let unrelated = data.path().join(".theme-import-abcdefghijklmnopqrstuvwx");
    for path in [&staged, &installed, &unrelated] {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join("index.js"), b"sample").unwrap();
    }
    fs::write(imports.join("unfinished"), b"sample").unwrap();

    cleanup_imports(data.path()).await.unwrap();

    assert!(fs::read_dir(imports).unwrap().next().is_none());
    for path in [&installed, &unrelated] {
        assert_eq!(fs::read(path.join("index.js")).unwrap(), b"sample");
    }
}

#[tokio::test]
async fn startup_reports_an_invalid_import_directory() {
    let data = tempfile::tempdir().unwrap();
    let imports = data.path().join(package::IMPORT_DIRECTORY);
    fs::write(&imports, b"sample").unwrap();
    let error = cleanup_imports(data.path()).await.unwrap_err();
    assert!(error.to_string().contains("清理主题导入暂存内容失败"));
    assert_eq!(fs::read(imports).unwrap(), b"sample");
}

#[tokio::test]
async fn file_changes_roll_back_when_theme_sql_fails() {
    let fixture = Fixture::new().await;
    let manifest = package_manifest("1.0").to_string();
    let bytes = zip_bytes(&[
        ("theme.json", manifest.as_bytes()),
        ("index.js", b"js"),
        ("style.css", b""),
    ]);
    let theme_dir = fixture.dir.path().join("themes/sample");
    fixture
        .database
        .write(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER reject_theme BEFORE INSERT ON themes WHEN NEW.id = 'sample'
            BEGIN SELECT RAISE(ABORT, 'test'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let staged = response_data(fixture.upload_package("sample.zip", &bytes).await).await;
    assert_eq!(
        fixture.confirm_package(&staged, false).await.status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(!theme_dir.exists());
    assert!(fixture
        .database
        .read(|conn| theme::read_theme(conn, "sample"))
        .await
        .unwrap()
        .is_none());

    fixture
        .database
        .write(|tx| {
            tx.execute_batch(
                "DROP TRIGGER reject_theme;
            CREATE TRIGGER reject_delete BEFORE DELETE ON themes WHEN OLD.id = 'sample'
            BEGIN SELECT RAISE(ABORT, 'test'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let staged = response_data(fixture.upload_package("sample.zip", &bytes).await).await;
    response_data(fixture.confirm_package(&staged, false).await).await;
    let stored = fixture
        .database
        .read(|conn| theme::read_theme(conn, "sample"))
        .await
        .unwrap()
        .unwrap();
    let response = fixture
        .request(
            "DELETE",
            "/api/v1/themes/sample",
            Value::Null,
            Some(&fixture.admin),
        )
        .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(theme_dir.join(&stored.revision).join("index.js").is_file());
    assert!(fixture
        .database
        .read(|conn| theme::read_theme(conn, "sample"))
        .await
        .unwrap()
        .is_some());
}
