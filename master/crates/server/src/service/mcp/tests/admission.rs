use super::*;
use std::sync::atomic::AtomicUsize;
use tokio::sync::Notify;

fn counted_body(reads: Arc<AtomicUsize>) -> Body {
    Body::from_stream(futures_util::stream::once(async move {
        reads.fetch_add(1, Ordering::SeqCst);
        Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"{"))
    }))
}

#[tokio::test]
async fn p5_mcp_malformed_json_counts_before_reading_and_recovers_after_the_window() {
    let env = Fixture::new(true).await;
    let (_, token) = env.token(&["pikalot:server:read"], &[]).await;
    for _ in 0..10 {
        let mut request = request(&token, rpc("ping"));
        *request.body_mut() = Body::from("{");
        let (status, value, _) = send(env.router.clone(), request).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(value["error"]["code"], -32700);
    }
    let reads = Arc::new(AtomicUsize::new(0));
    let mut limited = request(&token, rpc("ping"));
    *limited.body_mut() = counted_body(reads.clone());
    let (status, value, _) = send(env.router.clone(), limited).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(value["error"]["code"], -32029);
    assert_eq!(value["error"]["data"]["code"], "RATE_LIMITED");
    assert!(value["id"].is_null());
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    env.clock.store(NOW + 1000, Ordering::SeqCst);
    let mut restored = request(&token, rpc("ping"));
    *restored.body_mut() = counted_body(reads.clone());
    let (status, value, _) = send(env.router.clone(), restored).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(value["error"]["code"], -32700);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_disabled_streaming_request_does_not_read_the_body() {
    let env = Fixture::new(false).await;
    let (_, token) = env.token(&["pikalot:server:read"], &[]).await;
    let reads = Arc::new(AtomicUsize::new(0));
    let mut request = request(&token, rpc("ping"));
    *request.body_mut() = counted_body(reads.clone());
    let (status, value, _) = send(env.router.clone(), request).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(value["error"]["code"], -32002);
    assert!(value["id"].is_null());
    assert_eq!(reads.load(Ordering::SeqCst), 0);
    assert_eq!(env.mcp.0.slots.available_permits(), MAX_INFLIGHT);
    env.close().await;
}

#[tokio::test]
async fn p5_mcp_lagged_other_revocations_recheck_before_the_actual_token_is_revoked() {
    let env = Fixture::new(true).await;
    let (id, secret) = env.token(&["pikalot:server:exec"], &[1]).await;
    let token = api_token::authenticate(&env.db, &secret, NOW)
        .await
        .unwrap()
        .unwrap();
    let checks = Arc::new(AtomicUsize::new(0));
    let checked = checks.clone();
    let rechecked = Arc::new(Notify::new());
    let changed = rechecked.clone();
    let clock: account::Clock = Arc::new(move || {
        if checked.fetch_add(1, Ordering::SeqCst) == 1 {
            changed.notify_one();
        }
        NOW
    });
    let context = McpContext::new(
        AuthContext::with_clock(env.db.clone(), clock).with_relays(env.hub.relays().clone()),
        env.hub.clone(),
        env.runner.clone(),
        true,
    );
    let receiver = context.0.revoked.subscribe();
    for _ in 0..257 {
        context.0.revoked.send(id + 1).unwrap();
    }
    let waiting_context = context.clone();
    let waiter = tokio::spawn(async move {
        waiting_context.invalidated(&token, receiver).await;
    });
    tokio::time::timeout(Duration::from_secs(3), rechecked.notified())
        .await
        .unwrap();
    assert!(checks.load(Ordering::SeqCst) >= 2);
    assert!(!waiter.is_finished());
    env.db
        .write(move |tx| {
            tx.execute("DELETE FROM api_tokens WHERE id=?1", [id])?;
            Ok(())
        })
        .await
        .unwrap();
    context.revoke_token(id);
    tokio::time::timeout(Duration::from_secs(3), waiter)
        .await
        .unwrap()
        .unwrap();
    context.stop();
    context.wait().await;
    drop(context);
    env.close().await;
}
