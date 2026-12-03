use pikalot_ext_api::{MonitoringReader, MonitoringSample};
use std::collections::{BTreeMap, HashMap, HashSet};

const DAY_MS: i64 = 86_400_000;
const BEIJING_OFFSET_MS: i64 = 28_800_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub key: String,
    pub name: String,
    pub service_ids: Vec<i64>,
}

/// 将已有分组键和名称规范为三网运营商键，同时保留各组的手选服务映射。
pub fn normalize_groups(groups: Vec<Group>) -> Vec<Group> {
    let mut normalized = vec![
        Group {
            key: "ct".into(),
            name: "电信".into(),
            service_ids: Vec::new(),
        },
        Group {
            key: "cu".into(),
            name: "联通".into(),
            service_ids: Vec::new(),
        },
        Group {
            key: "cm".into(),
            name: "移动".into(),
            service_ids: Vec::new(),
        },
    ];
    let mut seen = [HashSet::new(), HashSet::new(), HashSet::new()];
    for group in groups {
        let key = operator_key(&group.key).or_else(|| operator_key(&group.name));
        let Some(key) = key else {
            continue;
        };
        let index = match key {
            "ct" => 0,
            "cu" => 1,
            "cm" => 2,
            _ => unreachable!(),
        };
        for service_id in group.service_ids {
            if seen[index].insert(service_id) {
                normalized[index].service_ids.push(service_id);
            }
        }
    }
    normalized
}

pub fn operator_key(value: &str) -> Option<&'static str> {
    match value.trim().to_ascii_lowercase().as_str() {
        "ct" | "telecom" | "china telecom" | "china_telecom" | "china-telecom" | "电信"
        | "中国电信" => Some("ct"),
        "cu" | "unicom" | "china unicom" | "china_unicom" | "china-unicom" | "联通"
        | "中国联通" => Some("cu"),
        "cm" | "mobile" | "china mobile" | "china_mobile" | "china-mobile" | "移动"
        | "中国移动" => Some("cm"),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    pub auto_by_operator: bool,
    pub groups: Vec<Group>,
    pub window_start: String,
    pub window_hours: u8,
    pub reference_service_id: Option<i64>,
}

impl Settings {
    pub fn valid_window(&self) -> bool {
        start_offset(&self.window_start).is_some() && (1..=24).contains(&self.window_hours)
    }

    /// 设置须已通过时间窗校验。
    pub fn empty_summary(&self, now_ms: i64) -> Summary {
        let offset = start_offset(&self.window_start).expect("时间窗起点须先校验");
        Summary {
            generated_at: now_ms,
            window_start: now_ms - (now_ms + BEIJING_OFFSET_MS - offset).rem_euclid(DAY_MS),
            window_start_time: self.window_start.clone(),
            groups: self
                .groups
                .iter()
                .map(|group| GroupLabel {
                    key: group.key.clone(),
                    name: group.name.clone(),
                })
                .collect(),
            nodes: BTreeMap::new(),
        }
    }
}

#[derive(Debug)]
pub struct Summary {
    pub generated_at: i64,
    pub window_start: i64,
    pub window_start_time: String,
    pub groups: Vec<GroupLabel>,
    pub nodes: BTreeMap<i64, NodeSummary>,
}

#[derive(Debug)]
pub struct GroupLabel {
    pub key: String,
    pub name: String,
}

#[derive(Debug)]
pub struct NodeSummary {
    pub blocked: bool,
    pub groups: BTreeMap<String, GroupSummary>,
}

#[derive(Debug)]
pub struct GroupSummary {
    pub latency_ms: Option<f64>,
    pub loss: Option<f64>,
}

fn start_offset(time: &str) -> Option<i64> {
    let [a, b, b':', c, d] = *time.as_bytes() else {
        return None;
    };
    if ![a, b, c, d].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let hour = (a - b'0') * 10 + b - b'0';
    let minute = (c - b'0') * 10 + d - b'0';
    (hour < 24 && minute < 60).then_some((i64::from(hour) * 60 + i64::from(minute)) * 60_000)
}

/// 设置须已通过时间窗校验。历史接口按 UTC 毫秒读取。
pub fn aggregate<R: MonitoringReader>(
    reader: &R,
    settings: &Settings,
    now_ms: i64,
) -> Result<Summary, R::Error> {
    let mut summary = settings.empty_summary(now_ms);
    let start = summary.window_start;
    let end = now_ms.min(start + i64::from(settings.window_hours) * 3_600_000);
    let targets: HashSet<_> = reader
        .targets()?
        .into_iter()
        .map(|target| target.id)
        .collect();
    for node in reader.nodes()? {
        let automatic = if settings.auto_by_operator {
            reader.operator_targets(node.id)?
        } else {
            BTreeMap::new()
        };
        let uncategorized: HashSet<i64> = automatic
            .get("other")
            .map(|ids| ids.iter().copied().collect())
            .unwrap_or_default();
        let group_ids: Vec<Vec<i64>> = settings
            .groups
            .iter()
            .map(|group| {
                if settings.auto_by_operator {
                    match automatic.get(&group.key).filter(|ids| !ids.is_empty()) {
                        Some(ids) => ids.clone(),
                        None => group
                            .service_ids
                            .iter()
                            .copied()
                            .filter(|id| uncategorized.contains(id))
                            .collect(),
                    }
                } else {
                    group.service_ids.clone()
                }
            })
            .collect();
        let selected: HashSet<i64> = group_ids.iter().flatten().copied().collect();
        let mut series = HashMap::<i64, Vec<MonitoringSample>>::new();
        if !selected.is_empty() || settings.reference_service_id.is_some() {
            for point in reader.history(node.id, now_ms - DAY_MS, now_ms + 1)? {
                if targets.contains(&point.service_id)
                    && (selected.contains(&point.service_id)
                        || Some(point.service_id) == settings.reference_service_id)
                {
                    series.entry(point.service_id).or_default().push(point);
                }
            }
        }
        let reference_reachable = settings
            .reference_service_id
            .and_then(|id| series.get(&id))
            .is_some_and(|points| {
                points
                    .iter()
                    .any(|p| (start..=end).contains(&p.ts) && rtt_weight(p) > 0.0)
            });
        let mut metrics = HashMap::new();
        for (id, points) in series {
            if !selected.contains(&id) {
                continue;
            }
            let mut stats = TargetSummary::default();
            for point in points.iter().filter(|p| (start..=end).contains(&p.ts)) {
                if let Some(loss) = point.packet_loss {
                    stats.loss_sum += loss;
                    stats.loss_count += 1;
                }
                stats.has_non_total_loss |= point.packet_loss != Some(100.0);
                let weight = rtt_weight(point);
                if weight > 0.0 {
                    stats.delay_sum += point.latency_ms.unwrap() * weight;
                    stats.delay_weight += weight;
                }
            }
            metrics.insert(id, stats);
        }
        let blocked = reference_reachable
            && !selected.is_empty()
            && selected.iter().all(|id| {
                metrics
                    .get(id)
                    .is_some_and(|stats| stats.loss_count > 0 && !stats.has_non_total_loss)
            });
        let mut groups = BTreeMap::new();
        for (group, ids) in settings.groups.iter().zip(group_ids) {
            let mut sums = TargetSummary::default();
            let mut seen = HashSet::new();
            for id in ids {
                if let Some(stats) = metrics.get(&id).filter(|_| seen.insert(id)) {
                    if stats.delay_weight > 0.0 {
                        sums.delay_sum += stats.delay_sum / stats.delay_weight;
                        sums.delay_weight += 1.0;
                    }
                    if stats.loss_count > 0 {
                        sums.loss_sum += stats.loss_sum / stats.loss_count as f64;
                        sums.loss_count += 1;
                    }
                }
            }
            if sums.loss_count > 0 || sums.delay_weight > 0.0 {
                groups.insert(
                    group.key.clone(),
                    GroupSummary {
                        latency_ms: (sums.delay_weight > 0.0)
                            .then(|| round(sums.delay_sum / sums.delay_weight, 100.0)),
                        loss: (sums.loss_count > 0)
                            .then(|| round(sums.loss_sum / sums.loss_count as f64, 10.0)),
                    },
                );
            }
        }
        summary
            .nodes
            .insert(node.id, NodeSummary { blocked, groups });
    }
    Ok(summary)
}

#[derive(Default)]
struct TargetSummary {
    delay_sum: f64,
    delay_weight: f64,
    loss_sum: f64,
    loss_count: usize,
    has_non_total_loss: bool,
}

fn round(value: f64, scale: f64) -> f64 {
    (value * scale).round() / scale
}

fn rtt_weight(point: &MonitoringSample) -> f64 {
    match (point.latency_ms, point.packet_loss) {
        (Some(_), Some(loss)) => 1.0 - loss / 100.0,
        (Some(delay), None) if delay > 0.0 => 1.0,
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pikalot_ext_api::{MonitoringTarget, Node};

    const START: i64 = 21_600_000;
    const HOUR: i64 = 3_600_000;

    #[test]
    fn normalizes_legacy_carrier_groups_and_preserves_unique_service_mappings() {
        assert_eq!(
            normalize_groups(vec![
                Group {
                    key: "telecom".into(),
                    name: "old label".into(),
                    service_ids: vec![1, 2],
                },
                Group {
                    key: "old-telecom-key".into(),
                    name: "China Telecom".into(),
                    service_ids: vec![2, 6],
                },
                Group {
                    key: "old-unicom-key".into(),
                    name: "中国联通".into(),
                    service_ids: vec![3],
                },
                Group {
                    key: "cm".into(),
                    name: "old mobile label".into(),
                    service_ids: vec![4],
                },
                Group {
                    key: "legacy".into(),
                    name: "Legacy".into(),
                    service_ids: vec![5],
                },
            ]),
            [
                Group {
                    key: "ct".into(),
                    name: "电信".into(),
                    service_ids: vec![1, 2, 6],
                },
                Group {
                    key: "cu".into(),
                    name: "联通".into(),
                    service_ids: vec![3],
                },
                Group {
                    key: "cm".into(),
                    name: "移动".into(),
                    service_ids: vec![4],
                },
            ]
        );
    }

    type FixtureRow = (i64, i64, i64, Option<f64>, Option<f64>);

    struct Fixture {
        rows: Vec<FixtureRow>,
        automatic: BTreeMap<String, Vec<i64>>,
        fail: bool,
    }

    impl MonitoringReader for Fixture {
        type Error = &'static str;

        fn nodes(&self) -> Result<Vec<Node>, Self::Error> {
            Ok((1..=4).map(|id| Node { id }).collect())
        }

        fn targets(&self) -> Result<Vec<MonitoringTarget>, Self::Error> {
            Ok((1..=3)
                .map(|id| MonitoringTarget {
                    id,
                    name: id.to_string(),
                })
                .collect())
        }

        fn operator_targets(
            &self,
            _node_id: i64,
        ) -> Result<BTreeMap<String, Vec<i64>>, Self::Error> {
            Ok(self.automatic.clone())
        }

        fn history(
            &self,
            node_id: i64,
            from_ms: i64,
            to_ms: i64,
        ) -> Result<Vec<MonitoringSample>, Self::Error> {
            if self.fail {
                return Err("读取失败");
            }
            Ok(self
                .rows
                .iter()
                .filter_map(|&(node, service_id, ts, latency_ms, packet_loss)| {
                    (node == node_id && (from_ms..to_ms).contains(&ts)).then_some(
                        MonitoringSample {
                            ts,
                            service_id,
                            latency_ms,
                            packet_loss,
                        },
                    )
                })
                .collect())
        }
    }

    fn settings() -> Settings {
        Settings {
            auto_by_operator: false,
            groups: vec![Group {
                key: "ct".into(),
                name: "电信".into(),
                service_ids: vec![1, 2],
            }],
            window_start: "14:00".into(),
            window_hours: 12,
            reference_service_id: Some(3),
        }
    }

    #[test]
    fn aggregates_cross_midnight_and_distinguishes_missing_from_total_loss() {
        let end = START + 12 * HOUR;
        let fixture = Fixture {
            rows: vec![
                (1, 1, START - 1, Some(0.0), Some(100.0)),
                (1, 1, START, Some(10.0), Some(0.0)),
                (1, 1, START + 1, Some(10.0), Some(0.0)),
                (1, 1, START + 2, Some(10.0), Some(0.0)),
                (1, 1, START + 3, Some(10.0), Some(0.0)),
                (1, 1, end, Some(200.0), Some(0.0)),
                (1, 1, end + 1, Some(1000.0), Some(0.0)),
                (1, 2, START, None, Some(100.0)),
                (2, 1, START, None, Some(100.0)),
                (2, 2, START, Some(0.0), Some(100.0)),
                (2, 3, end, Some(1.0), Some(0.0)),
                (3, 1, START, Some(0.0), Some(100.0)),
                (3, 3, end, Some(1.0), Some(0.0)),
                (4, 1, START - 1, Some(10.0), Some(0.0)),
                (4, 1, START, Some(0.0), Some(100.0)),
            ],
            automatic: BTreeMap::from([("ct".into(), vec![1, 2])]),
            fail: false,
        };
        let summary = aggregate(&fixture, &settings(), end + HOUR).unwrap();
        assert_eq!(summary.window_start, START);
        assert_eq!(summary.nodes[&1].groups["ct"].latency_ms, Some(48.0));
        assert_eq!(summary.nodes[&1].groups["ct"].loss, Some(50.0));
        assert!(summary.nodes[&2].blocked);
        assert_eq!(summary.nodes[&2].groups["ct"].loss, Some(100.0));
        assert!(!summary.nodes[&3].blocked);
        assert_eq!(summary.nodes[&3].groups["ct"].loss, Some(100.0));
        assert_eq!(summary.nodes[&4].groups["ct"].latency_ms, None);
        assert_eq!(summary.nodes[&4].groups["ct"].loss, Some(100.0));
        let next = aggregate(&fixture, &settings(), START + DAY_MS).unwrap();
        assert_eq!(next.window_start, START + DAY_MS);
        assert!(next
            .nodes
            .values()
            .all(|node| node.groups.is_empty() && !node.blocked));
    }

    #[test]
    fn uses_measured_packet_loss_instead_of_latency_heuristics() {
        let fixture = Fixture {
            rows: vec![
                (1, 1, START, Some(20.0), Some(25.0)),
                (1, 2, START, Some(40.0), Some(25.0)),
            ],
            automatic: BTreeMap::new(),
            fail: false,
        };
        let summary = aggregate(&fixture, &settings(), START + HOUR).unwrap();
        assert_eq!(summary.nodes[&1].groups["ct"].loss, Some(25.0));
    }

    #[test]
    fn retains_high_latency_weights_successes_and_does_not_guess_legacy_loss() {
        let fixture = Fixture {
            rows: vec![
                (1, 1, START, Some(30.0), Some(0.0)),
                (1, 1, START + 1, Some(300.0), Some(50.0)),
                (1, 1, START + 2, Some(0.0), Some(100.0)),
                (1, 2, START, Some(0.0), Some(0.0)),
                (2, 1, START, Some(40.0), None),
                (2, 2, START, Some(0.0), None),
            ],
            automatic: BTreeMap::new(),
            fail: false,
        };
        let summary = aggregate(&fixture, &settings(), START + HOUR).unwrap();
        assert_eq!(summary.nodes[&1].groups["ct"].latency_ms, Some(60.0));
        assert_eq!(summary.nodes[&1].groups["ct"].loss, Some(25.0));
        assert_eq!(summary.nodes[&2].groups["ct"].latency_ms, Some(40.0));
        assert_eq!(summary.nodes[&2].groups["ct"].loss, None);
        assert!(!summary.nodes[&2].blocked);
    }

    #[test]
    fn propagates_history_failure() {
        let fixture = Fixture {
            rows: vec![],
            automatic: BTreeMap::new(),
            fail: true,
        };
        assert_eq!(
            aggregate(&fixture, &settings(), START).unwrap_err(),
            "读取失败"
        );
    }

    #[test]
    fn automatic_groups_fall_back_to_manual_mapping_only_when_unmatched() {
        let mut settings = settings();
        settings.auto_by_operator = true;
        settings.groups[0].service_ids = vec![1, 3];
        let legacy = Fixture {
            rows: vec![
                (1, 1, START, Some(20.0), Some(0.0)),
                (1, 3, START, Some(80.0), Some(0.0)),
            ],
            automatic: BTreeMap::from([("other".into(), vec![1])]),
            fail: false,
        };
        let summary = aggregate(&legacy, &settings, START + HOUR).unwrap();
        assert_eq!(summary.nodes[&1].groups["ct"].latency_ms, Some(20.0));

        let classified = Fixture {
            rows: vec![
                (1, 1, START, Some(20.0), Some(0.0)),
                (1, 2, START, Some(40.0), Some(0.0)),
            ],
            automatic: BTreeMap::from([("ct".into(), vec![2]), ("other".into(), vec![1])]),
            fail: false,
        };
        let summary = aggregate(&classified, &settings, START + HOUR).unwrap();
        assert_eq!(summary.nodes[&1].groups["ct"].latency_ms, Some(40.0));
    }
}
