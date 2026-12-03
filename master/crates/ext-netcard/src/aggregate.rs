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
                    .any(|p| (start..=end).contains(&p.ts) && p.latency_ms.is_some_and(|d| d > 0.0))
            });
        let mut metrics = HashMap::new();
        for (id, mut points) in series {
            if !selected.contains(&id) {
                continue;
            }
            points.sort_by_key(|point| point.ts);
            let delays: Vec<_> = points.iter().map(|p| p.latency_ms.unwrap_or(0.0)).collect();
            let mut stats = TargetSummary::default();
            let mut positive = Vec::new();
            for (point, delay) in points.iter().zip(delays) {
                if (start..=end).contains(&point.ts) {
                    let loss = point
                        .packet_loss
                        .unwrap_or(if delay > 0.0 { 0.0 } else { 100.0 });
                    stats.loss_sum += loss;
                    stats.loss_count += 1;
                    stats.has_non_total_loss |= loss != 100.0;
                    if delay > 0.0 {
                        positive.push(delay);
                    }
                }
            }
            (stats.delay_sum, stats.delay_count) = filtered_delays(&mut positive);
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
                if let Some(stats) = metrics
                    .get(&id)
                    .filter(|s| s.loss_count > 0 && seen.insert(id))
                {
                    if stats.delay_count > 0 {
                        sums.delay_sum += stats.delay_sum / stats.delay_count as f64;
                        sums.delay_count += 1;
                    }
                    sums.loss_sum += stats.loss_sum / stats.loss_count as f64;
                    sums.loss_count += 1;
                }
            }
            if sums.loss_count > 0 {
                groups.insert(
                    group.key.clone(),
                    GroupSummary {
                        latency_ms: (sums.delay_count > 0)
                            .then(|| round(sums.delay_sum / sums.delay_count as f64, 100.0)),
                        loss: Some(round(sums.loss_sum / sums.loss_count as f64, 10.0)),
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
    delay_count: usize,
    loss_sum: f64,
    loss_count: usize,
    has_non_total_loss: bool,
}

fn round(value: f64, scale: f64) -> f64 {
    (value * scale).round() / scale
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    (values[(values.len() - 1) / 2] + values[values.len() / 2]) / 2.0
}

fn filtered_delays(values: &mut Vec<f64>) -> (f64, usize) {
    if values.len() >= 5 {
        let center = median(values);
        let mut deviations: Vec<_> = values.iter().map(|v| (v - center).abs()).collect();
        let limit = center
            + 40.0_f64
                .max(0.5 * center)
                .max(6.0 * median(&mut deviations));
        values.retain(|&v| v <= limit);
    }
    (values.iter().sum(), values.len())
}

/// 从升序延迟序列推算丢包百分比，空延迟以 0 表示。
pub fn infer_loss(delays: &[f64]) -> Vec<f64> {
    let width = (delays.len() / 10).clamp(3, 10);
    let mut previous = 0.0;
    delays
        .iter()
        .enumerate()
        .map(|(i, &delay)| {
            let raw = if delay == 0.0 {
                100.0
            } else if delay >= 10_000.0 {
                (60.0 + (delay - 10_000.0) / 1_000.0).min(95.0)
            } else if delay >= 3_000.0 {
                ((delay - 3_000.0) / 200.0).min(50.0)
            } else {
                let neighbors =
                    &delays[i.saturating_sub(width / 2)..delays.len().min(i + width.div_ceil(2))];
                let positive = || neighbors.iter().copied().filter(|&d| d > 0.0);
                let count = positive().count();
                if count <= 2 {
                    0.0
                } else {
                    let mean = positive().sum::<f64>() / count as f64;
                    let cv = (positive().map(|d| (d - mean).powi(2)).sum::<f64>() / count as f64)
                        .sqrt()
                        / mean;
                    let base = if cv > 0.8 {
                        (15.0 * cv).min(25.0)
                    } else if cv > 0.5 {
                        (8.0 * cv).min(10.0)
                    } else if cv > 0.3 {
                        (5.0 * cv).min(5.0)
                    } else {
                        0.0
                    };
                    base + (10.0 * (delay / mean - 2.5)).clamp(0.0, 15.0)
                }
            };
            previous = if i == 0 {
                raw
            } else {
                0.3 * raw + 0.7 * previous
            }
            .clamp(0.0, 100.0);
            round(previous, 100.0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pikalot_ext_api::{MonitoringTarget, Node};

    const START: i64 = 21_600_000;
    const HOUR: i64 = 3_600_000;

    #[test]
    fn estimates_and_smooths_fixed_sequences() {
        assert!(infer_loss(&[]).is_empty());
        assert_eq!(
            infer_loss(&[0.0, 100.0, 3_000.0, 5_000.0, 10_000.0, 50_000.0]),
            [100.0, 70.0, 49.0, 37.3, 44.11, 59.38]
        );
        assert_eq!(infer_loss(&[100.0, 100.0, 200.0]), [0.0, 0.53, 0.37]);
        assert_eq!(infer_loss(&[100.0, 100.0, 300.0]), [0.0, 1.36, 0.95]);
        assert_eq!(infer_loss(&[100.0, 100.0, 1_000.0]), [0.0, 4.77, 3.34]);
        let mut wide = vec![100.0; 100];
        wide[53] = 2_900.0;
        let loss = infer_loss(&wide);
        assert_eq!(loss[52], 19.0);
        assert_eq!(loss[53], 25.3);
    }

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

    struct Fixture {
        rows: Vec<(i64, i64, i64, Option<f64>)>,
        stored_packet_loss: Option<f64>,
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
                .filter_map(|&(node, service_id, ts, latency_ms)| {
                    (node == node_id && (from_ms..to_ms).contains(&ts)).then_some(
                        MonitoringSample {
                            ts,
                            service_id,
                            latency_ms,
                            packet_loss: self.stored_packet_loss,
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
                (1, 1, START - 1, Some(0.0)),
                (1, 1, START, Some(10.0)),
                (1, 1, START + 1, Some(10.0)),
                (1, 1, START + 2, Some(10.0)),
                (1, 1, START + 3, Some(10.0)),
                (1, 1, end, Some(200.0)),
                (1, 1, end + 1, Some(1000.0)),
                (1, 2, START, None),
                (2, 1, START, None),
                (2, 2, START, Some(0.0)),
                (2, 3, end, Some(1.0)),
                (3, 1, START, Some(0.0)),
                (3, 3, end, Some(1.0)),
                (4, 1, START - 1, Some(10.0)),
                (4, 1, START, Some(0.0)),
            ],
            stored_packet_loss: None,
            automatic: BTreeMap::from([("ct".into(), vec![1, 2])]),
            fail: false,
        };
        let summary = aggregate(&fixture, &settings(), end + HOUR).unwrap();
        assert_eq!(summary.window_start, START);
        assert_eq!(summary.nodes[&1].groups["ct"].latency_ms, Some(10.0));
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
            rows: vec![(1, 1, START, Some(20.0)), (1, 2, START, Some(40.0))],
            stored_packet_loss: Some(25.0),
            automatic: BTreeMap::new(),
            fail: false,
        };
        let summary = aggregate(&fixture, &settings(), START + HOUR).unwrap();
        assert_eq!(summary.nodes[&1].groups["ct"].loss, Some(25.0));
    }

    #[test]
    fn propagates_history_failure() {
        let fixture = Fixture {
            rows: vec![],
            stored_packet_loss: Some(0.0),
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
            rows: vec![(1, 1, START, Some(20.0)), (1, 3, START, Some(80.0))],
            stored_packet_loss: Some(0.0),
            automatic: BTreeMap::from([("other".into(), vec![1])]),
            fail: false,
        };
        let summary = aggregate(&legacy, &settings, START + HOUR).unwrap();
        assert_eq!(summary.nodes[&1].groups["ct"].latency_ms, Some(20.0));

        let classified = Fixture {
            rows: vec![(1, 1, START, Some(20.0)), (1, 2, START, Some(40.0))],
            stored_packet_loss: Some(0.0),
            automatic: BTreeMap::from([("ct".into(), vec![2]), ("other".into(), vec![1])]),
            fail: false,
        };
        let summary = aggregate(&classified, &settings, START + HOUR).unwrap();
        assert_eq!(summary.nodes[&1].groups["ct"].latency_ms, Some(40.0));
    }
}
