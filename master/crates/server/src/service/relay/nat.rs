use super::*;
use pikalot_core::nat::{self, NatRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

pub(super) struct NatEntry {
    pub(super) session: Arc<NatSession>,
    pub(super) ready: Option<oneshot::Sender<Result<DuplexStream, ()>>>,
    pub(super) deadline: Instant,
    pub(super) node_endpoint: Option<Endpoint>,
}

pub(super) struct NatSession {
    pub(super) token: String,
    pub(super) rule_id: i64,
    pub(super) node_id: i64,
    pub(super) connection: u64,
    visitor: Endpoint,
    stopped: CancellationToken,
    reason: OnceLock<ErrorCode>,
}

impl NatEntry {
    pub(super) fn endpoints(&self) -> impl Iterator<Item = &Endpoint> {
        std::iter::once(&self.session.visitor).chain(self.node_endpoint.iter())
    }
}

pub(crate) enum NatFailure {
    BadGateway,
    Timeout,
    Blocked,
}

pub(crate) struct NatLease {
    relays: Relays,
    session: Arc<NatSession>,
    armed: bool,
}

impl NatLease {
    pub(crate) fn cancellation(&self) -> CancellationToken {
        self.session.stopped.clone()
    }

    fn disarm(mut self) {
        self.armed = false;
    }

    fn failure(&self) -> NatFailure {
        if matches!(self.session.reason.get(), Some(ErrorCode::Blocked)) {
            NatFailure::Blocked
        } else {
            NatFailure::BadGateway
        }
    }
}

impl Drop for NatLease {
    fn drop(&mut self) {
        if self.armed {
            self.relays
                .registry
                .lock()
                .unwrap()
                .remove_nat(&self.session.token, ErrorCode::NodeOffline);
        }
    }
}

pub(crate) struct NatTunnel {
    pub(crate) stream: DuplexStream,
    pub(crate) lease: NatLease,
    pub(crate) tasks: TaskTracker,
}

impl Registry {
    pub(super) fn remove_nat(&mut self, token: &str, reason: ErrorCode) {
        if let Some(entry) = self.nats.remove(token) {
            let _ = entry.session.reason.set(reason);
            entry.session.stopped.cancel();
        }
    }

    pub(super) fn revoke_nat(&mut self, predicate: impl Fn(&NatEntry) -> bool, reason: ErrorCode) {
        let tokens: Vec<_> = self
            .nats
            .iter()
            .filter(|(_, entry)| predicate(entry))
            .map(|(token, _)| token.clone())
            .collect();
        for token in tokens {
            self.remove_nat(&token, reason);
        }
    }

    pub(super) fn nat_error(&mut self, node: i64, connection: u64, error: &StreamError) -> bool {
        let Some(entry) = self.nats.get_mut(&error.token) else {
            return false;
        };
        if entry.session.node_id == node && entry.session.connection == connection {
            if let Some(ready) = entry.ready.take() {
                let _ = ready.send(Err(()));
            }
        }
        true
    }
}

impl Relays {
    pub(in crate::service) fn disconnect_nat_connection(&self, node_id: i64, connection: u64) {
        self.registry.lock().unwrap().revoke_nat(
            |entry| entry.session.node_id == node_id && entry.session.connection == connection,
            ErrorCode::NodeOffline,
        );
    }

    pub(in crate::service) fn disconnect_nat_rules(&self, ids: &[i64]) {
        self.registry.lock().unwrap().revoke_nat(
            |entry| ids.contains(&entry.session.rule_id),
            ErrorCode::NodeOffline,
        );
    }

    pub(in crate::service) async fn open_nat(
        &self,
        ctx: RequestContext,
        rule: NatRule,
    ) -> Result<NatTunnel, NatFailure> {
        let connection = check_remote_node(&ctx.hub, rule.config.server_id, || false, || true)
            .map_err(|_| NatFailure::BadGateway)?;
        let token = account::random_token_hex().map_err(|_| NatFailure::BadGateway)?;
        let session = Arc::new(NatSession {
            token: token.clone(),
            rule_id: rule.id,
            node_id: rule.config.server_id,
            connection,
            visitor: ctx.endpoint.clone(),
            stopped: CancellationToken::new(),
            reason: OnceLock::new(),
        });
        let deadline = Instant::now() + self.nat_wait;
        let (ready, result) = oneshot::channel();
        {
            let mut registry = self.registry.lock().unwrap();
            if registry.stopped
                || ctx.endpoint.closing.is_cancelled()
                || registry.tokens.contains_key(&token)
                || registry.nats.contains_key(&token)
            {
                return Err(NatFailure::BadGateway);
            }
            registry.nats.insert(
                token.clone(),
                NatEntry {
                    session: session.clone(),
                    ready: Some(ready),
                    deadline: Instant::now() + self.token_ttl,
                    node_endpoint: None,
                },
            );
        }
        let lease = NatLease {
            relays: self.clone(),
            session,
            armed: true,
        };
        let stream = tokio::select! {
            biased;
            () = lease.session.stopped.cancelled() => return Err(lease.failure()),
            () = ctx.endpoint.closing.cancelled() => return Err(NatFailure::BadGateway),
            result = timeout_at(deadline, async {
                check(&ctx.auth, ClientIp(ctx.endpoint.ip))
                    .await
                    .map_err(|error| match error.code {
                        ErrorCode::Blocked => NatFailure::Blocked,
                        _ => NatFailure::BadGateway,
                    })?;
                let current = nat::matching_rule(ctx.auth.database(), rule.config.domain.clone())
                    .await
                    .map_err(|_| NatFailure::BadGateway)?;
                if !current.is_some_and(|current| {
                    current.id == rule.id
                        && current.config.server_id == rule.config.server_id
                        && current.config.local_address == rule.config.local_address
                }) {
                    return Err(NatFailure::BadGateway);
                }
                ctx.hub.send_open_stream(
                    rule.config.server_id,
                    connection,
                    OpenStream {
                        token,
                        kind: StreamKind::Nat.into(),
                        cols: None,
                        rows: None,
                        local_address: Some(rule.config.local_address),
                    },
                )
                .await
                .map_err(|_| NatFailure::BadGateway)?;
                result.await
                    .map_err(|_| NatFailure::BadGateway)?
                    .map_err(|_| NatFailure::BadGateway)
            }) => result.map_err(|_| NatFailure::Timeout)??,
        };
        Ok(NatTunnel {
            stream,
            lease,
            tasks: self.tasks.clone(),
        })
    }

    pub(super) async fn accept_nat(
        &self,
        ctx: RequestContext,
        token: String,
        ws: WebSocketUpgrade,
    ) -> Result<Response, ApiError> {
        let (lease, ready, task) = {
            let mut registry = self.registry.lock().unwrap();
            let entry = registry.nats.get_mut(&token).ok_or_else(not_found)?;
            if Instant::now() >= entry.deadline || ctx.endpoint.closing.is_cancelled() {
                return Err(not_found());
            }
            let ready = entry.ready.take().ok_or_else(not_found)?;
            entry.node_endpoint = Some(ctx.endpoint.clone());
            (
                NatLease {
                    relays: self.clone(),
                    session: entry.session.clone(),
                    armed: true,
                },
                ready,
                self.tasks.token(),
            )
        };
        check(&ctx.auth, ClientIp(ctx.endpoint.ip)).await?;
        if lease.session.stopped.is_cancelled() || ctx.endpoint.closing.is_cancelled() {
            return Err(not_found());
        }
        Ok(ws
            .max_frame_size(FRAME_LIMIT)
            .max_message_size(FRAME_LIMIT)
            .on_upgrade(move |socket| async move {
                let _task = task;
                let _lease = lease;
                let (client, node) = tokio::io::duplex(64 * 1024);
                if ready.send(Ok(client)).is_err() {
                    return;
                }
                tokio::select! {
                    biased;
                    () = _lease.session.stopped.cancelled() => {}
                    () = _lease.session.visitor.closing.cancelled() => {}
                    () = ctx.endpoint.closing.cancelled() => {}
                    () = copy_bytes(socket, node) => {
                        _lease.disarm();
                    }
                }
            }))
    }
}

async fn copy_bytes(socket: WebSocket, stream: DuplexStream) {
    let (mut outgoing, mut incoming) = socket.split();
    let (mut input, mut output) = tokio::io::split(stream);
    let (flush, mut pending_flush) = tokio::sync::mpsc::channel(1);
    let receive = async {
        while let Some(Ok(frame)) = incoming.next().await {
            match frame {
                Message::Binary(bytes) => {
                    if output.write_all(&bytes).await.is_err() {
                        return;
                    }
                }
                Message::Ping(_) => {
                    let _ = flush.try_send(());
                }
                Message::Pong(_) => {}
                Message::Close(_) | Message::Text(_) => return,
            }
        }
    };
    let send = async {
        let mut buffer = [0; 64 * 1024];
        loop {
            tokio::select! {
                read = input.read(&mut buffer) => match read {
                    Ok(0) | Err(_) => return,
                    Ok(count) => {
                        if outgoing.send(Message::Binary(buffer[..count].to_vec().into())).await.is_err() {
                            return;
                        }
                    }
                },
                Some(()) = pending_flush.recv() => {
                    if outgoing.flush().await.is_err() {
                        return;
                    }
                }
            }
        }
    };
    tokio::select! {
        () = receive => {}
        () = send => {}
    }
}
