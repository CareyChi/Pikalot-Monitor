use super::*;
use pikalot_core::api_token::AuthenticatedToken;
use tokio::sync::{mpsc, OwnedSemaphorePermit};

pub(in crate::service) const MCP_TEXT_LIMIT: usize = 8 * FRAME_LIMIT;

pub(super) struct McpEntry {
    pub(super) session: Arc<McpSession>,
    ready: Option<oneshot::Sender<Result<McpChannels, StreamError>>>,
    deadline: Instant,
    node_endpoint: Option<Endpoint>,
}

pub(super) struct McpSession {
    token: String,
    pub(super) node_id: i64,
    pub(super) connection: u64,
    pub(super) login: AuthenticatedToken,
    visitor: Endpoint,
    generation: CancellationToken,
    stopped: CancellationToken,
    reason: OnceLock<ErrorCode>,
}

impl McpSession {
    fn error(&self) -> ApiError {
        ApiError::new(
            self.reason
                .get()
                .copied()
                .unwrap_or(ErrorCode::UpstreamFailed),
            "文件数据连接已结束",
        )
    }
}

impl McpEntry {
    pub(super) fn endpoints(&self) -> impl Iterator<Item = &Endpoint> {
        std::iter::once(&self.session.visitor).chain(self.node_endpoint.iter())
    }
}

struct McpChannels {
    outgoing: mpsc::Sender<Message>,
    incoming: mpsc::Receiver<Message>,
}

struct McpLease {
    relays: Relays,
    session: Arc<McpSession>,
}

impl Drop for McpLease {
    fn drop(&mut self) {
        self.relays
            .registry
            .lock()
            .unwrap()
            .remove_mcp(&self.session.token, ErrorCode::UpstreamFailed);
    }
}

pub(in crate::service) struct McpFile {
    channels: McpChannels,
    lease: McpLease,
    _permit: OwnedSemaphorePermit,
}

impl McpFile {
    pub(in crate::service) async fn closed(&self) {
        tokio::select! {
            () = self.lease.session.stopped.cancelled() => {}
            () = self.lease.session.generation.cancelled() => {}
            () = self.channels.outgoing.closed() => {}
        }
    }

    pub(in crate::service) async fn send(&mut self, message: Message) -> Result<(), ApiError> {
        let valid = match &message {
            Message::Binary(bytes) => bytes.len() <= FRAME_LIMIT,
            Message::Text(text) => text.len() <= MCP_TEXT_LIMIT,
            _ => false,
        };
        if !valid {
            return Err(ApiError::new(
                ErrorCode::UpstreamFailed,
                "文件操作帧超过上限",
            ));
        }
        tokio::select! {
            biased;
            () = self.lease.session.stopped.cancelled() => Err(self.lease.session.error()),
            () = self.lease.session.generation.cancelled() => Err(self.lease.session.error()),
            response = self.channels.incoming.recv() => {
                let _ = response;
                Err(self.lease.session.error())
            }
            result = self.channels.outgoing.send(message) => result.map_err(|_| self.lease.session.error()),
        }
    }

    pub(in crate::service) async fn receive(&mut self) -> Result<Message, ApiError> {
        tokio::select! {
            biased;
            () = self.lease.session.stopped.cancelled() => Err(self.lease.session.error()),
            () = self.lease.session.generation.cancelled() => Err(self.lease.session.error()),
            response = self.channels.incoming.recv() => response.ok_or_else(|| self.lease.session.error()),
        }
    }
}

impl Registry {
    pub(super) fn remove_mcp(&mut self, token: &str, reason: ErrorCode) {
        if let Some(entry) = self.mcps.remove(token) {
            let _ = entry.session.reason.set(reason);
            entry.session.stopped.cancel();
        }
    }

    pub(super) fn revoke_mcp(&mut self, predicate: impl Fn(&McpEntry) -> bool, reason: ErrorCode) {
        let tokens: Vec<_> = self
            .mcps
            .iter()
            .filter(|(_, entry)| predicate(entry))
            .map(|(token, _)| token.clone())
            .collect();
        for token in tokens {
            self.remove_mcp(&token, reason);
        }
    }

    pub(super) fn mcp_error(&mut self, node: i64, connection: u64, error: &StreamError) -> bool {
        let Some(entry) = self.mcps.get_mut(&error.token) else {
            return false;
        };
        if entry.session.node_id == node && entry.session.connection == connection {
            if let Some(ready) = entry.ready.take() {
                let _ = ready.send(Err(error.clone()));
            }
        }
        true
    }
}

impl Relays {
    pub(in crate::service) fn disconnect_mcp_connection(&self, node: i64, connection: u64) {
        self.registry.lock().unwrap().revoke_mcp(
            |entry| entry.session.node_id == node && entry.session.connection == connection,
            ErrorCode::NodeOffline,
        );
    }

    pub(in crate::service) async fn open_mcp(
        &self,
        ctx: RequestContext,
        login: AuthenticatedToken,
        node: i64,
        generation: CancellationToken,
        permit: OwnedSemaphorePermit,
    ) -> Result<McpFile, ApiError> {
        let connection = check_remote_node(&ctx.hub, node, || false, || true)?;
        let token = account::random_token_hex().map_err(database_error)?;
        let session = Arc::new(McpSession {
            token: token.clone(),
            node_id: node,
            connection,
            login,
            visitor: ctx.endpoint.clone(),
            generation,
            stopped: CancellationToken::new(),
            reason: OnceLock::new(),
        });
        let (ready, result) = oneshot::channel();
        {
            let mut registry = self.registry.lock().unwrap();
            if registry.stopped
                || ctx.endpoint.closing.is_cancelled()
                || session.generation.is_cancelled()
            {
                return Err(not_found());
            }
            if registry.tokens.contains_key(&token)
                || registry.nats.contains_key(&token)
                || registry.mcps.contains_key(&token)
            {
                return Err(ApiError::new(ErrorCode::Internal, "创建文件数据连接失败"));
            }
            registry.mcps.insert(
                token.clone(),
                McpEntry {
                    session: session.clone(),
                    ready: Some(ready),
                    deadline: Instant::now() + self.token_ttl,
                    node_endpoint: None,
                },
            );
        }
        let lease = McpLease {
            relays: self.clone(),
            session,
        };
        let channels = tokio::select! {
            biased;
            () = lease.session.stopped.cancelled() => return Err(lease.session.error()),
            () = lease.session.generation.cancelled() => return Err(not_found()),
            () = ctx.endpoint.closing.cancelled() => return Err(offline()),
            result = tokio::time::timeout(self.node_wait, async {
                check(&ctx.auth, ClientIp(ctx.endpoint.ip)).await?;
                if api_token::active_expiry(ctx.auth.database(), &lease.session.login, ctx.auth.now_ms())
                    .await.map_err(database_error)?.is_none() {
                    return Err(unauthenticated());
                }
                ctx.hub.send_open_stream(node, connection, OpenStream {
                    token, kind: StreamKind::File.into(), cols: None, rows: None, local_address: None,
                }).await.map_err(command_error)?;
                result.await.map_err(|_| offline())?.map_err(|error| {
                    let error = stream_error(error);
                    ApiError::new(error.code, "节点建立文件数据连接失败")
                })
            }) => result.map_err(|_| timed_out())??,
        };
        Ok(McpFile {
            channels,
            lease,
            _permit: permit,
        })
    }

    pub(super) async fn accept_mcp(
        &self,
        ctx: RequestContext,
        token: String,
        ws: WebSocketUpgrade,
    ) -> Result<Response, ApiError> {
        let (node, connection) = {
            let registry = self.registry.lock().unwrap();
            let entry = registry.mcps.get(&token).ok_or_else(not_found)?;
            (entry.session.node_id, entry.session.connection)
        };
        if !ctx.hub.probe_connection_online(node, connection) {
            return Err(not_found());
        }
        let (session, ready, task) = {
            let mut registry = self.registry.lock().unwrap();
            let entry = registry.mcps.get_mut(&token).ok_or_else(not_found)?;
            if Instant::now() >= entry.deadline || ctx.endpoint.closing.is_cancelled() {
                return Err(not_found());
            }
            entry.node_endpoint = Some(ctx.endpoint.clone());
            (
                entry.session.clone(),
                entry.ready.take().ok_or_else(not_found)?,
                self.tasks.token(),
            )
        };
        check(&ctx.auth, ClientIp(ctx.endpoint.ip)).await?;
        if session.stopped.is_cancelled()
            || session.generation.is_cancelled()
            || ctx.endpoint.closing.is_cancelled()
        {
            return Err(not_found());
        }
        Ok(ws
            .max_frame_size(MCP_TEXT_LIMIT)
            .max_message_size(MCP_TEXT_LIMIT)
            .on_upgrade(move |socket| async move {
                let _task = task;
                let (outgoing, outbound) = mpsc::channel(1);
                let (inbound, incoming) = mpsc::channel(1);
                if ready.send(Ok(McpChannels { outgoing, incoming })).is_err() {
                    return;
                }
                let login = ApiAuth::Token(session.login.clone());
                tokio::select! {
                    biased;
                    () = session.stopped.cancelled() => {}
                    () = session.generation.cancelled() => {}
                    () = session.visitor.closing.cancelled() => {}
                    () = ctx.endpoint.closing.cancelled() => {}
                    () = watch_login(&ctx.auth, &login) => {
                        let _ = session.reason.set(ErrorCode::Unauthenticated);
                        session.stopped.cancel();
                    }
                    () = drive(socket, inbound, outbound) => {}
                }
            }))
    }
}

async fn drive(
    socket: WebSocket,
    inbound: mpsc::Sender<Message>,
    mut outbound: mpsc::Receiver<Message>,
) {
    let (mut outgoing, mut incoming) = socket.split();
    let (flush, mut flushing) = mpsc::channel(1);
    let receive = async {
        while let Some(Ok(message)) = incoming.next().await {
            match message {
                Message::Binary(ref bytes) if bytes.len() > FRAME_LIMIT => return,
                Message::Text(_) | Message::Binary(_) => {
                    if inbound.send(message).await.is_err() {
                        return;
                    }
                }
                Message::Ping(_) => {
                    let _ = flush.try_send(());
                }
                Message::Pong(_) => {}
                Message::Close(_) => return,
            }
        }
    };
    let send = async {
        loop {
            tokio::select! {
                message = outbound.recv() => match message {
                    Some(message) => if outgoing.send(message).await.is_err() { return; },
                    None => return,
                },
                Some(()) = flushing.recv() => if outgoing.flush().await.is_err() { return; },
            }
        }
    };
    tokio::select! {
        () = receive => {}
        () = send => {}
    }
}
