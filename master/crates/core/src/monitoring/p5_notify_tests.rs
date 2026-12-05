use super::*;
use crate::storage::migrations;

const NOW: i64 = 1_700_000_000_000;

async fn fixture() -> (tempfile::TempDir, Database, MonitoringEvents) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("monitor-notify.db")).unwrap();
    db.migrate(vec![migrations::core()]).await.unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO users(id,username,password_hash,role,agent_secret)
             VALUES(1,'admin','fake','admin','admin-fake'),(2,'legacy','fake','member','legacy-fake');
             INSERT INTO settings(key,value) VALUES('default_packet_size','1200'),('default_probe_mode','\"large\"'),('default_probe_interval_secs','30');
             INSERT INTO nodes(id,uuid,owner_id,name) VALUES(1,'one',2,'one'),(2,'two',1,'two');
             INSERT INTO notification_groups(id,owner_id,name,created_at,updated_at) VALUES(1,2,'legacy group',0,0);
             INSERT INTO tasks(id,owner_id,name,type,command,cover,server_ids,created_at,updated_at)
             VALUES(1,2,'one','trigger','fake','include','[1]',0,0),
                   (2,1,'two','trigger','fake','include','[2]',0,0);"
        )?;
        Ok(())
    }).await.unwrap();
    (dir, db, MonitoringEvents::default())
}

fn config() -> ServiceConfig {
    ServiceConfig {
        name: "https".into(),
        target: "https://example.invalid/".into(),
        cover: "include".into(),
        server_ids: vec![1],
        notification_group_id: Some(1),
        failure_task_ids: vec![1],
        recover_task_ids: vec![1],
        notify_failure: true,
        notify_latency: true,
        enable_trigger_tasks: true,
        ..ServiceConfig::default()
    }
}

fn raw(service_id: i64) -> ProbeWrite {
    ProbeWrite {
        node_id: 1,
        service_id,
        kind: "http".into(),
        target: "https://example.invalid/".into(),
        received_at: NOW,
        latency_ms: None,
        packet_loss: None,
        certificate: None,
    }
}

#[tokio::test]
async fn p5_monitor_references_accept_existing_resources_and_enforce_token_task_scope_atomically() {
    let (_dir, db, events) = fixture().await;
    let mut changed = events.subscribe();
    let access = NodeAccess::from_ids(&[1]);
    let saved = save_with_completion(
        &db,
        &events,
        ServiceWrite::Create { owner_id: 1 },
        access.clone(),
        config(),
        NOW,
        Default::default(),
        || {},
    )
    .await
    .unwrap();
    assert_eq!(saved.config.notification_group_id, Some(1));
    assert_eq!(saved.config.failure_task_ids, vec![1]);
    assert_eq!(changed.try_recv().unwrap(), MonitoringEvent::Changed);
    for (field, invalid) in [
        (
            "notification_group_id",
            ServiceConfig {
                notification_group_id: Some(999),
                ..config()
            },
        ),
        (
            "failure_task_ids",
            ServiceConfig {
                failure_task_ids: vec![2],
                ..config()
            },
        ),
        (
            "recover_task_ids",
            ServiceConfig {
                recover_task_ids: vec![999],
                ..config()
            },
        ),
    ] {
        let error = save_with_completion(
            &db,
            &events,
            ServiceWrite::Replace {
                id: saved.id,
                scope: None,
            },
            access.clone(),
            invalid,
            NOW + 1,
            Default::default(),
            || {},
        )
        .await
        .unwrap_err();
        assert!(matches!(error.downcast_ref::<ServiceError>(),
            Some(ServiceError::Validation(fields)) if fields.get(field).map(String::as_str)==Some("invalid_reference")));
        assert!(matches!(
            changed.try_recv(),
            Err(broadcast::error::TryRecvError::Empty)
        ));
        assert_eq!(
            list(&db, None, Default::default()).await.unwrap()[0].config,
            config()
        );
    }
    let deleted = db
        .write(|tx| {
            tx.execute("DELETE FROM tasks WHERE id=1", [])?;
            Ok(())
        })
        .await;
    assert!(deleted.is_ok());
    let error = save_with_completion(
        &db,
        &events,
        ServiceWrite::Replace {
            id: saved.id,
            scope: None,
        },
        access,
        config(),
        NOW + 2,
        Default::default(),
        || {},
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error.downcast_ref::<ServiceError>(),Some(ServiceError::Validation(fields))
        if fields.contains_key("failure_task_ids") && fields.contains_key("recover_task_ids"))
    );
}

#[tokio::test]
async fn p5_monitor_raw_results_return_current_config_without_creating_partial_latency_records() {
    let (_dir, db, events) = fixture().await;
    let service = save(
        &db,
        &events,
        ServiceWrite::Create { owner_id: 1 },
        config(),
        NOW,
    )
    .await
    .unwrap();
    let accepted = write_probe_result(&db, raw(service.id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(accepted, config());
    let count = db
        .read(|connection| {
            Ok(
                connection.query_row("SELECT count(*) FROM probe_records", [], |row| {
                    row.get::<_, i64>(0)
                })?,
            )
        })
        .await
        .unwrap();
    assert_eq!(count, 0);
    let end = NOW + 30 * 86_400_000;
    let write = ProbeWrite {
        latency_ms: Some(12.5),
        certificate: Some(Certificate {
            not_after: end,
            issuer: "A".into(),
            sha256: "a".repeat(64),
        }),
        ..raw(service.id)
    };
    assert!(write_probe_result(&db, write).await.unwrap().is_some());
    let row = db
        .read(move |connection| {
            Ok(connection.query_row(
                "SELECT node_id,service_id,ts,latency_ms FROM probe_records",
                [],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, f64>(3)?,
                    ))
                },
            )?)
        })
        .await
        .unwrap();
    assert_eq!(row, (1, service.id, NOW, 12.5));
    let old = ProbeWrite {
        received_at: NOW - 1,
        certificate: Some(Certificate {
            not_after: end - 1,
            issuer: "older".into(),
            sha256: "b".repeat(64),
        }),
        ..raw(service.id)
    };
    assert!(write_probe_result(&db, old).await.unwrap().is_some());
    let cert = list(&db, None, Default::default())
        .await
        .unwrap()
        .remove(0)
        .certificate
        .unwrap();
    assert_eq!(
        (cert.not_after, cert.issuer, cert.sha256),
        (end, "A".into(), "a".repeat(64))
    );
}

#[tokio::test]
async fn p5_monitor_rejected_result_cannot_notify_after_target_coverage_or_resource_deletion() {
    let (_dir, db, events) = fixture().await;
    let service = save(
        &db,
        &events,
        ServiceWrite::Create { owner_id: 1 },
        config(),
        NOW,
    )
    .await
    .unwrap();
    let id = service.id;
    let mut changed = config();
    changed.target = "https://other.invalid/".into();
    save(
        &db,
        &events,
        ServiceWrite::Replace { id, scope: None },
        changed,
        NOW + 1,
    )
    .await
    .unwrap();
    assert!(write_probe_result(&db, raw(id)).await.unwrap().is_none());
    let changed = ServiceConfig {
        server_ids: vec![2],
        ..config()
    };
    save(
        &db,
        &events,
        ServiceWrite::Replace { id, scope: None },
        changed,
        NOW + 2,
    )
    .await
    .unwrap();
    assert!(write_probe_result(&db, raw(id)).await.unwrap().is_none());
    save(
        &db,
        &events,
        ServiceWrite::Replace { id, scope: None },
        config(),
        NOW + 3,
    )
    .await
    .unwrap();
    let missing = ProbeWrite {
        node_id: 999,
        ..raw(id)
    };
    assert!(write_probe_result(&db, missing).await.unwrap().is_none());
    delete(&db, &events, None, vec![id]).await.unwrap();
    assert!(write_probe_result(&db, raw(id)).await.unwrap().is_none());
    let count = db
        .read(|connection| {
            Ok(connection.query_row(
        "SELECT (SELECT count(*) FROM probe_records)+(SELECT count(*) FROM service_certificates)",
        [],|row|row.get::<_,i64>(0))?)
        })
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn inherited_probe_mode_tracks_system_settings_without_overriding_fixed_modes() {
    let (_dir, db, events) = fixture().await;
    let mut changes = events.subscribe();
    for mode in [ProbeMode::Default, ProbeMode::Large, ProbeMode::Small] {
        let saved = save(
            &db,
            &events,
            ServiceWrite::Create { owner_id: 1 },
            ServiceConfig {
                name: mode.as_str().into(),
                kind: "tcp".into(),
                target: "example.com:443".into(),
                probe_mode: Some(mode),
                packet_size: Some(900),
                ..ServiceConfig::default()
            },
            NOW,
        )
        .await
        .unwrap();
        assert_eq!(saved.config.probe_mode, Some(mode));
        assert_eq!(changes.try_recv().unwrap(), MonitoringEvent::Changed);
    }
    let probes = probes_for_node(&db, 1, None).await.unwrap();
    assert_eq!(
        probes.iter().map(|p| p.packet_size).collect::<Vec<_>>(),
        [Some(900), Some(900), None]
    );
    for (mode, expected) in [
        ("small", [None, Some(900), None]),
        ("large", [Some(900), Some(900), None]),
    ] {
        crate::settings::update_system_settings_and_monitoring(
            &db,
            serde_json::json!({"default_probe_mode": mode})
                .as_object()
                .unwrap()
                .clone(),
            events.clone(),
            |_| Ok(|| {}),
        )
        .await
        .unwrap();
        assert_eq!(changes.try_recv().unwrap(), MonitoringEvent::Changed);
        let probes = probes_for_node(&db, 1, None).await.unwrap();
        assert_eq!(
            probes.iter().map(|p| p.packet_size).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            list(&db, None, Default::default())
                .await
                .unwrap()
                .iter()
                .map(|s| s.config.probe_mode)
                .collect::<Vec<_>>(),
            [
                Some(ProbeMode::Default),
                Some(ProbeMode::Large),
                Some(ProbeMode::Small)
            ]
        );
    }
}

#[tokio::test]
async fn inherited_probe_interval_tracks_system_settings_and_keeps_explicit_intervals() {
    let (_dir, db, events) = fixture().await;
    let mut changes = events.subscribe();
    for inherit in [true, false] {
        let saved = save(
            &db,
            &events,
            ServiceWrite::Create { owner_id: 1 },
            ServiceConfig {
                name: format!("interval-{inherit}"),
                target: "https://example.com/".into(),
                interval_secs: 15,
                use_default_interval: inherit,
                ..ServiceConfig::default()
            },
            NOW,
        )
        .await
        .unwrap();
        assert_eq!(saved.config.use_default_interval, inherit);
        assert_eq!(saved.config.interval_secs, 15);
        assert_eq!(saved.effective_interval_secs, if inherit { 30 } else { 15 });
        assert_eq!(changes.try_recv().unwrap(), MonitoringEvent::Changed);
    }
    for interval in [2, 5] {
        crate::settings::update_system_settings_and_monitoring(
            &db,
            serde_json::json!({"default_probe_interval_secs": interval})
                .as_object()
                .unwrap()
                .clone(),
            events.clone(),
            |_| Ok(|| {}),
        )
        .await
        .unwrap();
        assert_eq!(changes.try_recv().unwrap(), MonitoringEvent::Changed);
        let probes = probes_for_node(&db, 1, None).await.unwrap();
        assert_eq!(
            probes.iter().map(|p| p.interval_secs).collect::<Vec<_>>(),
            [interval, 15]
        );
        assert_eq!(
            list(&db, None, Default::default())
                .await
                .unwrap()
                .iter()
                .map(|s| s.effective_interval_secs)
                .collect::<Vec<_>>(),
            [interval, 15]
        );
    }
}
