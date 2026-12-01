use super::account::Clock;
use std::{
    collections::HashMap,
    future::Future,
    hash::Hash,
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

struct CacheEntry<V> {
    value: V,
    expires_at: i64,
    inserted_seq: u64,
}

struct InFlight<V, E> {
    id: u64,
    rx: watch::Receiver<Option<Result<V, E>>>,
    waiters: usize,
}

struct CacheState<K, V, E> {
    entries: HashMap<K, CacheEntry<V>>,
    in_flight: HashMap<K, InFlight<V, E>>,
    next_seq: u64,
    next_flight_id: u64,
}

/// 等待者登记守卫：客户端取消（future 丢弃）时递减计数；
/// 最后一个等待者离开时移除在途登记，触发后台任务取消。
struct WaiterGuard<K, V, E>
where
    K: Eq + Hash,
{
    state: Arc<Mutex<CacheState<K, V, E>>>,
    key: K,
    flight_id: u64,
    armed: bool,
}

impl<K, V, E> Drop for WaiterGuard<K, V, E>
where
    K: Eq + Hash,
{
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let remove = if let Some(flight) = state.in_flight.get_mut(&self.key) {
            if flight.id == self.flight_id {
                flight.waiters = flight.waiters.saturating_sub(1);
                flight.waiters == 0
            } else {
                false
            }
        } else {
            false
        };
        if remove {
            state.in_flight.remove(&self.key);
        }
    }
}

/// 后台加载任务的异常清理守卫：防止 `loader` panic 时留下僵尸在途条目。
struct FlightCleanupGuard<K, V, E>
where
    K: Eq + Hash,
{
    state: Arc<Mutex<CacheState<K, V, E>>>,
    key: K,
    flight_id: u64,
    armed: bool,
}

impl<K, V, E> Drop for FlightCleanupGuard<K, V, E>
where
    K: Eq + Hash,
{
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state
            .in_flight
            .get(&self.key)
            .is_some_and(|flight| flight.id == self.flight_id)
        {
            state.in_flight.remove(&self.key);
        }
    }
}

/// 带到期时间、条目数量上界与同键并发合并的内存缓存（D04）。
///
/// - 仅缓存 `Ok` 结果，失败结果不缓存；
/// - 同一键并发未命中时由独立任务只执行一次 `loader`，任一客户端取消不影响其余等待者；
/// - 全部等待者取消时移除在途登记并中止后台加载，避免任务泄漏；
/// - 主动驱逐同时移出在途键，被驱逐的在途加载完成后不写入缓存，也不交给驱逐后到达的请求。
pub(super) struct SingleflightCache<K, V, E> {
    ttl_ms: i64,
    max_entries: usize,
    clock: Clock,
    state: Arc<Mutex<CacheState<K, V, E>>>,
}

impl<K, V, E> Clone for SingleflightCache<K, V, E> {
    fn clone(&self) -> Self {
        Self {
            ttl_ms: self.ttl_ms,
            max_entries: self.max_entries,
            clock: Arc::clone(&self.clock),
            state: Arc::clone(&self.state),
        }
    }
}

enum Lookup<V, E> {
    Hit(V),
    Wait {
        flight_id: u64,
        rx: watch::Receiver<Option<Result<V, E>>>,
    },
    Spawn {
        flight_id: u64,
        tx: watch::Sender<Option<Result<V, E>>>,
        rx: watch::Receiver<Option<Result<V, E>>>,
    },
}

impl<K, V, E> SingleflightCache<K, V, E>
where
    K: Clone + Eq + Hash + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
    E: Clone + Send + Sync + 'static,
{
    pub(super) fn new(ttl_ms: i64, max_entries: usize, clock: Clock) -> Self {
        Self {
            ttl_ms,
            max_entries,
            clock,
            state: Arc::new(Mutex::new(CacheState {
                entries: HashMap::new(),
                in_flight: HashMap::new(),
                next_seq: 0,
                next_flight_id: 0,
            })),
        }
    }

    pub(super) fn purge_expired(&self) {
        let now = (self.clock)();
        self.state
            .lock()
            .unwrap()
            .entries
            .retain(|_, entry| now < entry.expires_at);
    }

    fn join_or_create_flight(state: &mut CacheState<K, V, E>, key: &K) -> Lookup<V, E> {
        if let Some(flight) = state.in_flight.get_mut(key) {
            flight.waiters += 1;
            return Lookup::Wait {
                flight_id: flight.id,
                rx: flight.rx.clone(),
            };
        }
        let flight_id = state.next_flight_id;
        state.next_flight_id = state.next_flight_id.wrapping_add(1);
        let (tx, rx) = watch::channel(None);
        state.in_flight.insert(
            key.clone(),
            InFlight {
                id: flight_id,
                rx: rx.clone(),
                waiters: 1,
            },
        );
        Lookup::Spawn { flight_id, tx, rx }
    }

    pub(super) async fn get_or_load<F, Fut>(
        &self,
        key: K,
        loader: F,
        on_cancelled: impl Fn() -> E,
    ) -> Result<V, E>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<V, E>> + Send + 'static,
    {
        let now_ms = (self.clock)();
        let lookup = {
            let mut state = self.state.lock().unwrap();
            if let Some(entry) = state.entries.get(&key) {
                if now_ms < entry.expires_at {
                    Lookup::Hit(entry.value.clone())
                } else {
                    state.entries.remove(&key);
                    Self::join_or_create_flight(&mut state, &key)
                }
            } else {
                Self::join_or_create_flight(&mut state, &key)
            }
        };

        let (flight_id, mut rx, spawn_tx) = match lookup {
            Lookup::Hit(value) => return Ok(value),
            Lookup::Wait { flight_id, rx } => (flight_id, rx, None),
            Lookup::Spawn { flight_id, tx, rx } => (flight_id, rx, Some(tx)),
        };

        let mut waiter_guard = WaiterGuard {
            state: Arc::clone(&self.state),
            key: key.clone(),
            flight_id,
            armed: true,
        };

        if let Some(tx) = spawn_tx {
            let fut = loader();
            let state = Arc::clone(&self.state);
            let clock = Arc::clone(&self.clock);
            let ttl_ms = self.ttl_ms;
            let max_entries = self.max_entries;
            let spawn_key = key;
            tokio::spawn(async move {
                let mut cleanup = FlightCleanupGuard {
                    state: Arc::clone(&state),
                    key: spawn_key.clone(),
                    flight_id,
                    armed: true,
                };
                let result = tokio::select! {
                    biased;
                    () = tx.closed() => return,
                    result = fut => result,
                };
                let finish_ms = (clock)();
                {
                    let mut state = state.lock().unwrap();
                    cleanup.armed = false;
                    let still_current = state
                        .in_flight
                        .get(&spawn_key)
                        .is_some_and(|flight| flight.id == flight_id);
                    if still_current {
                        state.in_flight.remove(&spawn_key);
                        if let Ok(ref value) = result {
                            if ttl_ms > 0 && max_entries > 0 {
                                state
                                    .entries
                                    .retain(|_, entry| finish_ms < entry.expires_at);
                                if !state.entries.contains_key(&spawn_key)
                                    && state.entries.len() >= max_entries
                                {
                                    if let Some(oldest_key) = state
                                        .entries
                                        .iter()
                                        .min_by_key(|(_, entry)| entry.inserted_seq)
                                        .map(|(k, _)| k.clone())
                                    {
                                        state.entries.remove(&oldest_key);
                                    }
                                }
                                let seq = state.next_seq;
                                state.next_seq = state.next_seq.wrapping_add(1);
                                state.entries.insert(
                                    spawn_key,
                                    CacheEntry {
                                        value: value.clone(),
                                        expires_at: finish_ms.saturating_add(ttl_ms),
                                        inserted_seq: seq,
                                    },
                                );
                            }
                        }
                    }
                }
                let _ = tx.send(Some(result));
            });
        }

        let result = match rx.wait_for(|value| value.is_some()).await {
            Ok(guard) => guard.as_ref().unwrap().clone(),
            Err(_) => Err(on_cancelled()),
        };
        waiter_guard.armed = false;
        result
    }

    /// 主动驱逐满足条件的缓存条目及在途加载（如节点删除、隐藏或可见范围变化时）。
    pub(super) fn evict_where(&self, pred: impl Fn(&K) -> bool) {
        let mut state = self.state.lock().unwrap();
        state.entries.retain(|key, _| !pred(key));
        state.in_flight.retain(|key, _| !pred(key));
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.state.lock().unwrap().entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
    use tokio::sync::{Barrier, Notify};

    #[tokio::test]
    async fn coalesces_100_concurrent_requests_into_single_load_and_expires_after_ttl() {
        let clock_val = Arc::new(AtomicI64::new(1_000_000));
        let clock: Clock = {
            let clock_val = Arc::clone(&clock_val);
            Arc::new(move || clock_val.load(Ordering::SeqCst))
        };
        let cache: SingleflightCache<i64, String, &'static str> =
            SingleflightCache::new(60_000, 16, clock);
        let loads = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        let started = Arc::new(Notify::new());
        let barrier = Arc::new(Barrier::new(100));

        let mut handles = Vec::with_capacity(100);
        for _ in 0..100 {
            let cache = cache.clone();
            let loads = Arc::clone(&loads);
            let gate = Arc::clone(&gate);
            let started = Arc::clone(&started);
            let barrier = Arc::clone(&barrier);
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                cache
                    .get_or_load(
                        42,
                        || {
                            let loads = Arc::clone(&loads);
                            let gate = Arc::clone(&gate);
                            let started = Arc::clone(&started);
                            async move {
                                loads.fetch_add(1, Ordering::SeqCst);
                                started.notify_one();
                                gate.notified().await;
                                Ok::<_, &'static str>("payload-42".into())
                            }
                        },
                        || "cancelled",
                    )
                    .await
            }));
        }

        started.notified().await;
        tokio::task::yield_now().await;
        gate.notify_waiters();

        for handle in handles {
            assert_eq!(handle.await.unwrap().unwrap(), "payload-42");
        }
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert_eq!(cache.len(), 1);

        // TTL 内命中缓存不重新生成。
        clock_val.store(1_059_999, Ordering::SeqCst);
        let cached = cache
            .get_or_load(
                42,
                || {
                    let loads = Arc::clone(&loads);
                    async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, &'static str>("unexpected".into())
                    }
                },
                || "cancelled",
            )
            .await
            .unwrap();
        assert_eq!(cached, "payload-42");
        assert_eq!(loads.load(Ordering::SeqCst), 1);

        // TTL 到期后重新生成。
        clock_val.store(1_060_000, Ordering::SeqCst);
        let refreshed = cache
            .get_or_load(
                42,
                || {
                    let loads = Arc::clone(&loads);
                    async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, &'static str>("payload-42-v2".into())
                    }
                },
                || "cancelled",
            )
            .await
            .unwrap();
        assert_eq!(refreshed, "payload-42-v2");
        assert_eq!(loads.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn failure_is_not_cached_and_waiters_do_not_hang_on_error_or_cancel() {
        let clock: Clock = Arc::new(|| 1_000_000);
        let cache: SingleflightCache<i64, String, &'static str> =
            SingleflightCache::new(60_000, 16, clock);
        let loads = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Notify::new());
        let started = Arc::new(Notify::new());

        let leader = {
            let cache = cache.clone();
            let loads = Arc::clone(&loads);
            let gate = Arc::clone(&gate);
            let started = Arc::clone(&started);
            tokio::spawn(async move {
                cache
                    .get_or_load(
                        7,
                        || async move {
                            loads.fetch_add(1, Ordering::SeqCst);
                            started.notify_one();
                            gate.notified().await;
                            Err::<String, _>("upstream-fail")
                        },
                        || "cancelled",
                    )
                    .await
            })
        };
        started.notified().await;
        let follower = {
            let cache = cache.clone();
            let loads = Arc::clone(&loads);
            tokio::spawn(async move {
                cache
                    .get_or_load(
                        7,
                        || async move {
                            loads.fetch_add(1, Ordering::SeqCst);
                            Ok::<_, &'static str>("should-not-run".into())
                        },
                        || "cancelled",
                    )
                    .await
            })
        };
        tokio::task::yield_now().await;
        gate.notify_waiters();

        assert_eq!(leader.await.unwrap(), Err("upstream-fail"));
        assert_eq!(follower.await.unwrap(), Err("upstream-fail"));
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert_eq!(cache.len(), 0);
    }

    #[tokio::test]
    async fn leader_cancel_does_not_fail_waiters_and_cancels_loader_when_all_waiters_drop() {
        struct DropSignal(Arc<Notify>);
        impl Drop for DropSignal {
            fn drop(&mut self) {
                self.0.notify_one();
            }
        }

        let clock: Clock = Arc::new(|| 1_000_000);
        let cache: SingleflightCache<i64, String, &'static str> =
            SingleflightCache::new(60_000, 16, clock);
        let loads = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());

        let leader = {
            let cache = cache.clone();
            let loads = Arc::clone(&loads);
            let started = Arc::clone(&started);
            let gate = Arc::clone(&gate);
            tokio::spawn(async move {
                cache
                    .get_or_load(
                        8,
                        || async move {
                            loads.fetch_add(1, Ordering::SeqCst);
                            started.notify_one();
                            gate.notified().await;
                            Ok::<_, &'static str>("payload-8".into())
                        },
                        || "cancelled",
                    )
                    .await
            })
        };
        started.notified().await;

        let follower = {
            let cache = cache.clone();
            let loads = Arc::clone(&loads);
            tokio::spawn(async move {
                cache
                    .get_or_load(
                        8,
                        || async move {
                            loads.fetch_add(1, Ordering::SeqCst);
                            Ok::<_, &'static str>("unexpected".into())
                        },
                        || "cancelled",
                    )
                    .await
            })
        };
        tokio::task::yield_now().await;

        // 领导者请求被客户端取消，等待者仍应成功拿到结果且只生成一次。
        leader.abort();
        let _ = leader.await;
        gate.notify_waiters();
        assert_eq!(follower.await.unwrap(), Ok("payload-8".into()));
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert_eq!(cache.len(), 1);

        // 全部等待者都取消时，后台 loader 任务立即中止（不泄漏/不永不结束），后续请求按需重新生成。
        let started2 = Arc::new(Notify::new());
        let loader_dropped = Arc::new(Notify::new());
        let sole_waiter = {
            let cache = cache.clone();
            let loads = Arc::clone(&loads);
            let started2 = Arc::clone(&started2);
            let loader_dropped = Arc::clone(&loader_dropped);
            tokio::spawn(async move {
                cache
                    .get_or_load(
                        9,
                        || async move {
                            let _drop_signal = DropSignal(loader_dropped);
                            loads.fetch_add(1, Ordering::SeqCst);
                            started2.notify_one();
                            std::future::pending::<Result<String, &'static str>>().await
                        },
                        || "cancelled",
                    )
                    .await
            })
        };
        started2.notified().await;
        sole_waiter.abort();
        let _ = sole_waiter.await;
        tokio::time::timeout(std::time::Duration::from_secs(2), loader_dropped.notified())
            .await
            .expect("全部等待者取消后后台加载任务未中止");
        assert_eq!(loads.load(Ordering::SeqCst), 2);
        assert_eq!(cache.len(), 1);

        // 之后有新请求到达时才重新生成。
        let reloaded = cache
            .get_or_load(
                9,
                || {
                    let loads = Arc::clone(&loads);
                    async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, &'static str>("payload-9-fresh".into())
                    }
                },
                || "cancelled",
            )
            .await
            .unwrap();
        assert_eq!(reloaded, "payload-9-fresh");
        assert_eq!(loads.load(Ordering::SeqCst), 3);
        assert_eq!(cache.len(), 2);
    }

    #[tokio::test]
    async fn evict_during_inflight_skips_caching_and_forces_reload_for_later_requests() {
        let clock: Clock = Arc::new(|| 1_000_000);
        let cache: SingleflightCache<i64, String, &'static str> =
            SingleflightCache::new(60_000, 16, clock);
        let loads = Arc::new(AtomicUsize::new(0));
        let started = Arc::new(Notify::new());
        let gate = Arc::new(Notify::new());

        let first = {
            let cache = cache.clone();
            let loads = Arc::clone(&loads);
            let started = Arc::clone(&started);
            let gate = Arc::clone(&gate);
            tokio::spawn(async move {
                cache
                    .get_or_load(
                        10,
                        || async move {
                            loads.fetch_add(1, Ordering::SeqCst);
                            started.notify_one();
                            gate.notified().await;
                            Ok::<_, &'static str>("stale-visible-data".into())
                        },
                        || "cancelled",
                    )
                    .await
            })
        };
        started.notified().await;

        // 加载期间发生驱逐（模拟节点被隐藏/删除）。
        cache.evict_where(|&k| k == 10);

        // 驱逐之后到达的请求不得复用旧的在途加载，必须重新执行 loader 判定。
        let later = cache
            .get_or_load(
                10,
                || {
                    let loads = Arc::clone(&loads);
                    async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        Err::<String, _>("not-found")
                    }
                },
                || "cancelled",
            )
            .await;
        assert_eq!(later, Err("not-found"));
        assert_eq!(loads.load(Ordering::SeqCst), 2);

        // 放行旧的在途加载：它完成后不得把旧结果写入缓存。
        gate.notify_waiters();
        assert_eq!(first.await.unwrap(), Ok("stale-visible-data".into()));
        assert_eq!(cache.len(), 0);

        // 再次请求依然重新执行 loader，不会命中旧的 stale 数据。
        let after = cache
            .get_or_load(
                10,
                || {
                    let loads = Arc::clone(&loads);
                    async move {
                        loads.fetch_add(1, Ordering::SeqCst);
                        Err::<String, _>("not-found")
                    }
                },
                || "cancelled",
            )
            .await;
        assert_eq!(after, Err("not-found"));
        assert_eq!(loads.load(Ordering::SeqCst), 3);
        assert_eq!(cache.len(), 0);
    }

    #[tokio::test]
    async fn purge_releases_expired_values_without_a_lookup() {
        use std::sync::atomic::AtomicI64;

        let now = Arc::new(AtomicI64::new(1000));
        let clock: Clock = {
            let now = now.clone();
            Arc::new(move || now.load(Ordering::SeqCst))
        };
        let cache = SingleflightCache::new(60_000, 16, clock);
        let value = cache
            .get_or_load(
                1,
                || async { Ok(Arc::new(vec![0_u8; 1024])) },
                || "cancelled",
            )
            .await
            .unwrap();
        let weak = Arc::downgrade(&value);
        drop(value);
        now.store(60_999, Ordering::SeqCst);
        cache.purge_expired();
        assert!(weak.upgrade().is_some());
        now.store(61_000, Ordering::SeqCst);
        cache.purge_expired();
        assert!(weak.upgrade().is_none());
    }

    #[tokio::test]
    async fn enforces_max_entries_and_eviction() {
        let clock: Clock = Arc::new(|| 1_000_000);
        let cache: SingleflightCache<i64, i64, &'static str> =
            SingleflightCache::new(60_000, 3, clock);
        for id in 1..=5 {
            assert_eq!(
                cache
                    .get_or_load(id, || async move { Ok(id * 10) }, || "cancelled")
                    .await
                    .unwrap(),
                id * 10
            );
        }
        assert_eq!(cache.len(), 3);
        cache.evict_where(|&k| k == 5);
        assert_eq!(cache.len(), 2);
    }
}
