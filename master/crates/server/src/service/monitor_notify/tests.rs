use super::*;

const NOW: i64 = 1_700_000_000_000;
const DAY: i64 = 86_400_000;

fn config() -> ServiceConfig {
    ServiceConfig {
        name: "website".into(),
        target: "https://example.invalid/".into(),
        cover: "include".into(),
        server_ids: vec![1, 2],
        notify_failure: true,
        enable_trigger_tasks: true,
        failure_task_ids: vec![11],
        recover_task_ids: vec![12],
        ..ServiceConfig::default()
    }
}

fn observation(node_id: i64, success: bool, at: i64) -> Observation {
    Observation {
        node_id,
        at,
        success,
        error: (!success).then(|| "HTTP 503".into()),
        latency_ms: None,
        certificate: None,
    }
}

fn apply(memory: &mut Memory, config: &ServiceConfig, value: Observation) -> Effects {
    let context = NodeContext {
        id: value.node_id,
        name: format!("node-{}", value.node_id),
        ..NodeContext::default()
    };
    memory.observe(1, config, &context, value)
}

fn cert(issuer: &str, not_after: i64, verified: bool) -> ObservedCertificate {
    ObservedCertificate {
        issuer: issuer.into(),
        not_after,
        verified,
    }
}

fn with_cert(node_id: i64, at: i64, certificate: ObservedCertificate) -> Observation {
    Observation {
        certificate: Some(certificate),
        ..observation(node_id, true, at)
    }
}

fn changes(effects: &Effects) -> usize {
    effects
        .messages
        .iter()
        .filter(|body| matches!(body, MessageBody::CertificateChange { .. }))
        .count()
}

fn expiry(effects: &Effects) -> usize {
    effects
        .messages
        .iter()
        .filter(|body| matches!(body, MessageBody::CertificateExpiry { .. }))
        .count()
}

#[test]
fn p5_monitor_availability_boundaries_use_thirty_raw_results_across_nodes() {
    for (successes, total, expected) in [
        (20, 20, Availability::Healthy),
        (19, 20, Availability::Low),
        (17, 20, Availability::Low),
        (16, 20, Availability::Failed),
        (0, 1, Availability::Failed),
    ] {
        let results = (0..total).map(|index| (1, index < successes)).collect();
        assert_eq!(Availability::from_results(&results), expected);
    }
    let config = config();
    let mut memory = Memory::default();
    for index in 0..30 {
        let effects = apply(
            &mut memory,
            &config,
            observation(1 + index % 2, true, NOW + index),
        );
        assert!(effects.messages.is_empty());
        assert!(effects.task_ids.is_empty());
    }
    assert!(apply(&mut memory, &config, observation(1, false, NOW + 30))
        .messages
        .is_empty());
    let low = apply(&mut memory, &config, observation(2, false, NOW + 31));
    assert_eq!(low.task_ids, vec![11]);
    assert!(matches!(&low.messages[0],MessageBody::Monitor {
        state:MonitorState::LowAvailability,node,error:Some(error),..
    } if node=="node-2" && error=="HTTP 503"));
    for index in 0..3 {
        let effects = apply(
            &mut memory,
            &config,
            observation(1, false, NOW + 32 + index),
        );
        assert!(effects.messages.is_empty());
        assert!(effects.task_ids.is_empty());
    }
    let failed = apply(&mut memory, &config, observation(1, false, NOW + 35));
    assert!(failed.task_ids.is_empty());
    assert!(matches!(&failed.messages[0],MessageBody::Monitor {
        state:MonitorState::Failed,availability,..
    } if *availability==80.0));
    let mut recoveries = 0;
    let mut low_transitions = 0;
    for index in 0..40 {
        let effects = apply(&mut memory, &config, observation(2, true, NOW + 36 + index));
        if !effects.task_ids.is_empty() {
            assert_eq!(effects.task_ids, vec![12]);
            recoveries += 1;
        }
        low_transitions += effects
            .messages
            .iter()
            .filter(|body| {
                matches!(
                    body,
                    MessageBody::Monitor {
                        state: MonitorState::LowAvailability,
                        ..
                    }
                )
            })
            .count();
    }
    assert_eq!(recoveries, 1);
    assert_eq!(low_transitions, 1);
    assert_eq!(memory.services[&1].results.len(), 30);
    assert_eq!(memory.services[&1].status, Availability::Healthy);
}

#[test]
fn p5_monitor_latency_only_uses_completed_averages_and_independent_direction_silences() {
    let mut config = config();
    config.notify_failure = false;
    config.enable_trigger_tasks = false;
    config.notify_latency = true;
    config.min_latency_ms = 10;
    config.max_latency_ms = 20;
    let mut memory = Memory::default();
    assert!(apply(&mut memory, &config, observation(1, true, NOW))
        .messages
        .is_empty());
    for value in [10.0, 20.0] {
        let input = Observation {
            latency_ms: Some(value),
            ..observation(1, true, NOW)
        };
        assert!(apply(&mut memory, &config, input).messages.is_empty());
    }
    let first = apply(
        &mut memory,
        &config,
        Observation {
            latency_ms: Some(20.01),
            ..observation(1, true, NOW)
        },
    );
    assert!(matches!(
        &first.messages[0],
        MessageBody::Latency {
            direction: LatencyDirection::AboveMaximum,
            ..
        }
    ));
    assert!(apply(
        &mut memory,
        &config,
        Observation {
            latency_ms: Some(99.0),
            ..observation(1, true, NOW + 899_999)
        }
    )
    .messages
    .is_empty());
    assert_eq!(
        apply(
            &mut memory,
            &config,
            Observation {
                latency_ms: Some(99.0),
                ..observation(1, true, NOW + 900_000)
            }
        )
        .messages
        .len(),
        1
    );
    assert_eq!(memory.services[&1].nodes[&1].latency_high.seconds, 1800);
    assert_eq!(
        apply(
            &mut memory,
            &config,
            Observation {
                latency_ms: Some(99.0),
                ..observation(2, true, NOW + 900_001)
            }
        )
        .messages
        .len(),
        1
    );
    let low = apply(
        &mut memory,
        &config,
        Observation {
            latency_ms: Some(9.99),
            ..observation(1, true, NOW + 900_001)
        },
    );
    assert!(matches!(
        &low.messages[0],
        MessageBody::Latency {
            direction: LatencyDirection::BelowMinimum,
            ..
        }
    ));
    assert!(apply(
        &mut memory,
        &config,
        Observation {
            latency_ms: Some(15.0),
            ..observation(1, true, NOW + 900_002)
        }
    )
    .messages
    .is_empty());
    assert_eq!(
        apply(
            &mut memory,
            &config,
            Observation {
                latency_ms: Some(99.0),
                ..observation(1, true, NOW + 900_003)
            }
        )
        .messages
        .len(),
        1
    );
    assert_eq!(memory.services[&1].nodes[&1].latency_high.seconds, 900);
    config.min_latency_ms = 0;
    config.max_latency_ms = 0;
    for value in [0.0, 1.0e100] {
        assert!(apply(
            &mut memory,
            &config,
            Observation {
                latency_ms: Some(value),
                ..observation(1, true, NOW + 900_004)
            }
        )
        .messages
        .is_empty());
    }
}

#[test]
fn p5_monitor_certificates_compare_only_verified_per_node_baselines_and_both_fields() {
    let config = config();
    let mut memory = Memory::default();
    let end = NOW + 30 * DAY;
    assert_eq!(
        changes(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW, cert("A", end, true))
        )),
        0
    );
    assert_eq!(
        changes(&apply(
            &mut memory,
            &config,
            with_cert(2, NOW, cert("other", end + DAY, true))
        )),
        0
    );
    assert_eq!(
        changes(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 1, cert("untrusted", end + DAY, false))
        )),
        0
    );
    assert_eq!(
        memory.services[&1].nodes[&1]
            .certificate
            .as_ref()
            .unwrap()
            .issuer,
        "A"
    );
    assert_eq!(
        changes(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 2, cert("B", end, true))
        )),
        0
    );
    assert_eq!(
        changes(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 3, cert("B", end + DAY, true))
        )),
        0
    );
    let changed = apply(
        &mut memory,
        &config,
        with_cert(1, NOW + 4, cert("C", end + 2 * DAY, true)),
    );
    assert_eq!(changes(&changed), 1);
    assert!(
        matches!(&changed.messages[0],MessageBody::CertificateChange {
        old_issuer,issuer,old_not_after,not_after,..
    } if old_issuer=="B" && issuer=="C" && *old_not_after==(end+DAY)/1000 && *not_after==(end+2*DAY)/1000)
    );
    assert_eq!(
        changes(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 5, cert("D", end + 3 * DAY, true))
        )),
        0
    );
    let next = apply(
        &mut memory,
        &config,
        with_cert(1, NOW + 900_004, cert("E", end + 4 * DAY, true)),
    );
    assert_eq!(changes(&next), 1);
    assert!(
        matches!(&next.messages[0],MessageBody::CertificateChange { old_issuer,.. } if old_issuer=="D")
    );
    assert_eq!(memory.services[&1].nodes[&1].change.seconds, 1800);
    assert_eq!(
        changes(&apply(
            &mut Memory::default(),
            &config,
            with_cert(1, NOW, cert("E", end + 4 * DAY, true))
        )),
        0
    );

    let mut failed = Memory::default();
    let mut disabled = config.clone();
    disabled.notify_failure = false;
    let mut first = with_cert(1, NOW, cert("A", end, true));
    first.success = false;
    apply(&mut failed, &disabled, first);
    let mut second = with_cert(1, NOW + 1, cert("B", end + DAY, true));
    second.success = false;
    assert_eq!(changes(&apply(&mut failed, &config, second)), 1);
}

#[test]
fn p5_monitor_expiry_includes_unverified_and_expired_certificates_and_resets_on_renewal() {
    let config = config();
    let mut memory = Memory::default();
    assert_eq!(
        expiry(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW, cert("A", NOW + 7 * DAY + 1, false))
        )),
        0
    );
    assert_eq!(
        expiry(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW, cert("A", NOW + 7 * DAY, false))
        )),
        1
    );
    assert_eq!(
        expiry(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 1, cert("A", NOW + 7 * DAY, false))
        )),
        0
    );
    assert_eq!(
        expiry(&apply(
            &mut memory,
            &config,
            with_cert(2, NOW + 1, cert("A", NOW - 1, false))
        )),
        1
    );
    assert_eq!(
        expiry(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 900_000, cert("A", NOW + 7 * DAY, false))
        )),
        1
    );
    assert_eq!(memory.services[&1].nodes[&1].expiry.seconds, 1800);
    assert_eq!(
        expiry(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 900_001, cert("A", NOW + 30 * DAY, false))
        )),
        0
    );
    assert_eq!(
        expiry(&apply(
            &mut memory,
            &config,
            with_cert(1, NOW + 900_002, cert("A", NOW + DAY, false))
        )),
        1
    );
    let mut disabled = config;
    disabled.notify_failure = false;
    assert_eq!(
        expiry(&apply(
            &mut Memory::default(),
            &disabled,
            with_cert(1, NOW, cert("A", NOW + DAY, false))
        )),
        0
    );
}

#[test]
fn p5_monitor_switches_disable_messages_without_disabling_independent_trigger_tasks() {
    let mut config = config();
    config.notify_failure = false;
    config.notify_latency = false;
    config.enable_trigger_tasks = false;
    config.min_latency_ms = 100;
    let mut memory = Memory::default();
    let value = Observation {
        latency_ms: Some(1.0),
        certificate: Some(cert("A", NOW + DAY, false)),
        ..observation(1, false, NOW)
    };
    let effects = apply(&mut memory, &config, value);
    assert!(effects.messages.is_empty());
    assert!(effects.task_ids.is_empty());
    config.enable_trigger_tasks = true;
    let mut memory = Memory::default();
    let failure = apply(&mut memory, &config, observation(1, false, NOW));
    assert!(failure.messages.is_empty());
    assert_eq!(failure.task_ids, vec![11]);
    let mut recoveries = 0;
    for index in 1..=30 {
        let effects = apply(&mut memory, &config, observation(2, true, NOW + index));
        assert!(effects.messages.is_empty());
        if !effects.task_ids.is_empty() {
            assert_eq!(effects.task_ids, vec![12]);
            recoveries += 1;
        }
    }
    assert_eq!(recoveries, 1);
}

#[test]
fn p5_monitor_memory_removes_deleted_resources_and_restarts_changed_targets() {
    let config = config();
    let mut memory = Memory::default();
    for node in [1, 2] {
        apply(
            &mut memory,
            &config,
            with_cert(node, NOW, cert("A", NOW + 30 * DAY, true)),
        );
    }
    let context = NodeContext {
        id: 1,
        name: "one".into(),
        ..NodeContext::default()
    };
    memory.observe(
        2,
        &config,
        &context,
        with_cert(1, NOW, cert("A", NOW + 30 * DAY, true)),
    );
    memory.remove_node(1);
    assert_eq!(memory.services[&1].results.len(), 1);
    assert_eq!(memory.services[&1].nodes.len(), 1);
    assert!(!memory.services[&1].nodes.contains_key(&1));
    assert!(memory.services[&2].results.is_empty());
    let mut reduced = config.clone();
    reduced.server_ids = vec![1];
    memory.reconcile(&BTreeMap::from([(1, &reduced)]), &BTreeSet::from([2]));
    assert_eq!(memory.services.len(), 1);
    assert!(memory.services[&1].results.is_empty());
    assert!(memory.services[&1].nodes.is_empty());
    let mut changed = config.clone();
    changed.target = "https://other.invalid/".into();
    memory.reconcile(&BTreeMap::from([(1, &changed)]), &BTreeSet::from([1, 2]));
    assert!(memory.services.is_empty());
    assert_eq!(
        changes(&apply(
            &mut memory,
            &changed,
            with_cert(1, NOW, cert("B", NOW + 40 * DAY, true))
        )),
        0
    );
    changed.kind = "tcp".into();
    memory.reconcile(&BTreeMap::from([(1, &changed)]), &BTreeSet::from([1, 2]));
    assert!(memory.services.is_empty());
}
