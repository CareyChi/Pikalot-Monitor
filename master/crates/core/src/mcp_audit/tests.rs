use super::*;
use crate::storage::migrations;

#[tokio::test]
async fn p5_mcp_audit_bounds_unicode_and_retains_records_without_account_foreign_keys() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("audit.db")).unwrap();
    db.migrate(vec![migrations::core()]).await.unwrap();
    append(
        &db,
        Record {
            created_at: 1,
            user_id: 777,
            token_id: 888,
            tool: "server.exec".into(),
            node_id: Some(999),
            args_sha256: "hash".into(),
            args_summary: "界".repeat(600),
            error: Some(("NODE_OFFLINE".into(), "错".repeat(600))),
            duration_ms: 4,
            ip: "127.0.0.1".into(),
        },
    )
    .await
    .unwrap();
    db.read(|c| {
        let actual = c.query_row("SELECT length(args_summary),length(error_message),result,user_id,token_id FROM mcp_audit", [], |r|
            Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,i64>(3)?,r.get::<_,i64>(4)?)))?;
        assert_eq!(actual, (512,512,"error".into(),777,888));
        Ok(())
    }).await.unwrap();
    db.close().await.unwrap();
}

#[tokio::test]
async fn p5_mcp_audit_cleanup_uses_index_and_stops_between_bounded_batches() {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("audit.db")).unwrap();
    db.migrate(vec![migrations::core()]).await.unwrap();
    db.write(|tx| {
        tx.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<5001)
            INSERT INTO mcp_audit(created_at,user_id,token_id,tool,args_sha256,result,duration_ms,ip)
            SELECT 0,1,1,'meta.whoami','hash','ok',0,'127.0.0.1' FROM n;
            INSERT INTO mcp_audit(created_at,user_id,token_id,tool,args_sha256,result,duration_ms,ip)
            VALUES(1,1,1,'meta.whoami','hash','ok',0,'127.0.0.1');")?;
        Ok(())
    }).await.unwrap();
    let checks = std::sync::atomic::AtomicUsize::new(0);
    assert_eq!(
        cleanup(&db, RETENTION_MS + 1, || checks
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            > 0)
        .await
        .unwrap(),
        5000
    );
    assert_eq!(cleanup(&db, RETENTION_MS + 1, || false).await.unwrap(), 1);
    db.read(|c| {
        assert_eq!(c.query_row("SELECT count(*) FROM mcp_audit", [], |r| r.get::<_,i64>(0))?, 1);
        let mut query = c.prepare("EXPLAIN QUERY PLAN SELECT id FROM mcp_audit WHERE created_at < ?1 ORDER BY created_at LIMIT 5000")?;
        let plans = query.query_map([1], |r| r.get::<_,String>(3))?.collect::<rusqlite::Result<Vec<_>>>()?;
        assert!(plans.iter().any(|p| p.contains("idx_mcp_audit_created_at")));
        assert!(plans.iter().all(|p| !p.contains("SCAN")));
        Ok(())
    }).await.unwrap();
    db.close().await.unwrap();
}
