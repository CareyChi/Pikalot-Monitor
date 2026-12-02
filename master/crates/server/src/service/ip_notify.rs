use super::{
    agent::{AgentHub, NodeEvent, PublicIpChangedEvent},
    notify::{Message, MessageBody, Notifier},
};
use pikalot_core::{
    settings::p5::{self, IpChangeNotify},
    storage::{Database, Result},
};
use std::{net::IpAddr, sync::Arc};
use tokio::{sync::broadcast, task::JoinHandle};
use tokio_util::sync::CancellationToken;

fn display(address: &str, show_full: bool) -> String {
    if show_full {
        return address.to_owned();
    }
    match address.parse::<IpAddr>() {
        Ok(IpAddr::V4(address)) => {
            let octets = address.octets();
            format!("{}.{}.*.*", octets[0], octets[1])
        }
        Ok(IpAddr::V6(address)) => {
            let groups = address.segments();
            format!(
                "{:04x}:{:04x}:{:04x}:{:04x}:*:*:*:*",
                groups[0], groups[1], groups[2], groups[3]
            )
        }
        Err(_) => String::new(),
    }
}

fn change_text(config: &IpChangeNotify, event: &PublicIpChangedEvent) -> Option<(String, String)> {
    let selected = config.server_ids.contains(&event.node_id);
    let covered = match config.cover.as_str() {
        "include" => selected,
        "exclude" => !selected,
        _ => false,
    };
    if !config.enabled || !covered {
        return None;
    }
    let mut old = Vec::new();
    let mut new = Vec::new();
    for (previous, current) in [
        (&event.old_ipv4, &event.ipv4),
        (&event.old_ipv6, &event.ipv6),
    ] {
        if let Some(previous) = previous
            .as_deref()
            .filter(|previous| Some(*previous) != current.as_deref())
        {
            old.push(display(previous, config.show_full_ip));
            new.push(
                current
                    .as_deref()
                    .map(|address| display(address, config.show_full_ip))
                    .unwrap_or_else(|| "-".into()),
            );
        }
    }
    (!old.is_empty()).then(|| (old.join(" "), new.join(" ")))
}

async fn notify(
    database: &Database,
    notifier: &Notifier,
    event: PublicIpChangedEvent,
) -> Result<()> {
    let config = p5::load(database).await?.ip_change_notify;
    let Some((old, new)) = change_text(&config, &event) else {
        return Ok(());
    };
    let Some(mut node) = notifier.capture_node(event.node_id).await? else {
        return Ok(());
    };
    node.ipv4 = event.ipv4;
    node.ipv6 = event.ipv6;
    notifier.enqueue(
        config.notification_group_id,
        Message {
            body: MessageBody::IpChange {
                node: node.name.clone(),
                old,
                new,
            },
            node: Some(node),
        },
    );
    Ok(())
}

async fn run(
    database: Arc<Database>,
    notifier: Notifier,
    mut events: broadcast::Receiver<NodeEvent>,
    stop: CancellationToken,
) {
    loop {
        let event = tokio::select! {
            biased;
            _ = stop.cancelled() => break,
            event = events.recv() => event,
        };
        match event {
            Ok(NodeEvent::PublicIpChanged(event)) => {
                let node_id = event.node_id;
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => break,
                    result = notify(&database, &notifier, event) => {
                        if result.is_err() {
                            tracing::warn!(node_id, "生成IP变更通知失败");
                        }
                    }
                }
            }
            Ok(NodeEvent::Online(_) | NodeEvent::Offline(_)) => {}
            Err(broadcast::error::RecvError::Lagged(count)) => {
                tracing::warn!(count, "IP变更通知订阅滞后，部分中间事件已丢失");
            }
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

pub(super) fn start(
    database: Arc<Database>,
    hub: &AgentHub,
    notifier: Notifier,
    stop: CancellationToken,
) -> JoinHandle<()> {
    let events = hub.subscribe_events();
    tokio::spawn(run(database, notifier, events, stop))
}

#[cfg(test)]
mod tests;
