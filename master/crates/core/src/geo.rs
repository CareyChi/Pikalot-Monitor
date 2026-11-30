#[path = "geo_regions.rs"]
mod regions;

use crate::storage::{Database, Result};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub fn valid_region(code: &str) -> bool {
    regions::REGIONS
        .binary_search_by_key(&code, |row| row.0)
        .is_ok()
}

pub fn region_by_name(name: &str) -> Option<&'static str> {
    regions::REGIONS
        .iter()
        .find(|(_, full, short)| name == *full || (!short.is_empty() && name == *short))
        .map(|(code, _, _)| *code)
}

pub fn select_ip(v4: Option<&str>, v6: Option<&str>, prefer_v6: bool) -> Option<IpAddr> {
    let v4 = v4
        .and_then(|ip| ip.parse::<Ipv4Addr>().ok())
        .map(IpAddr::V4);
    let v6 = v6
        .and_then(|ip| ip.parse::<Ipv6Addr>().ok())
        .map(IpAddr::V6);
    if prefer_v6 {
        v6.or(v4)
    } else {
        v4.or(v6)
    }
}

pub struct GeoTarget {
    pub ip: Option<IpAddr>,
    pub saved_ip: Option<IpAddr>,
}

pub async fn target(
    database: &Database,
    node_id: i64,
    owner_id: Option<i64>,
) -> Result<Option<GeoTarget>> {
    database
        .read(move |connection| {
            Ok(connection
                .query_row(
                    "SELECT n.ipv4, n.ipv6, n.use_ipv6_for_region, g.ip
                     FROM nodes n LEFT JOIN node_geo g ON g.node_id = n.id
                     WHERE n.id = ?1 AND (?2 IS NULL OR n.owner_id = ?2)",
                    params![node_id, owner_id],
                    |row| {
                        let v4: Option<String> = row.get(0)?;
                        let v6: Option<String> = row.get(1)?;
                        let saved: Option<String> = row.get(3)?;
                        Ok(GeoTarget {
                            ip: select_ip(v4.as_deref(), v6.as_deref(), row.get(2)?),
                            saved_ip: saved.and_then(|ip| ip.parse().ok()),
                        })
                    },
                )
                .optional()?)
        })
        .await
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GeoResult {
    pub region_detected: Option<&'static str>,
    pub region_ip: IpAddr,
    pub region_checked_at: i64,
}

pub async fn save(database: &Database, node_id: i64, result: GeoResult) -> Result<bool> {
    database
        .write(move |tx| {
            Ok(tx.execute(
                "INSERT INTO node_geo (node_id, region, ip, checked_at)
                 SELECT id, ?2, ?3, ?4 FROM nodes WHERE id = ?1
                 ON CONFLICT (node_id) DO UPDATE SET
                    region = excluded.region, ip = excluded.ip, checked_at = excluded.checked_at",
                params![
                    node_id,
                    result.region_detected,
                    result.region_ip.to_string(),
                    result.region_checked_at
                ],
            )? == 1)
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_valid_reported_addresses_and_iso_codes() {
        let v4 = Some("192.0.2.1");
        let v6 = Some("2001:db8::1");
        assert_eq!(select_ip(v4, v6, false), v4.and_then(|ip| ip.parse().ok()));
        assert_eq!(select_ip(v4, v6, true), v6.and_then(|ip| ip.parse().ok()));
        assert_eq!(
            select_ip(None, v6, false),
            v6.and_then(|ip| ip.parse().ok())
        );
        assert_eq!(
            select_ip(v4, Some("invalid"), true),
            v4.and_then(|ip| ip.parse().ok())
        );
        assert_eq!(select_ip(Some("invalid"), None, false), None);
        for code in ["CN", "HK", "MO", "TW", "BQ", "SS"] {
            assert!(valid_region(code));
        }
        for code in ["XK", "UK", "AN", "cn", "", "JP "] {
            assert!(!valid_region(code));
        }
        assert_eq!(region_by_name("中国香港特别行政区"), Some("HK"));
        assert_eq!(region_by_name("香港"), Some("HK"));
        assert_eq!(region_by_name("香港附近"), None);
    }
}
