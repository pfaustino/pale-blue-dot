use crate::ledger::LedgerEntry;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

/// Live throughput from verified work already finished on this device.
/// This does not start extra compute.
pub fn snapshot(ledger: &[LedgerEntry], units: &[Value]) -> Value {
    snapshot_at(ledger, units, Utc::now())
}

pub fn snapshot_at(ledger: &[LedgerEntry], units: &[Value], now: DateTime<Utc>) -> Value {
    let hour_ago = now - chrono::Duration::hours(1);
    let day_ago = now - chrono::Duration::hours(24);
    let mut last_hour = 0u64;
    let mut last_day = 0u64;
    for entry in ledger {
        if entry.kind != "unit_verified" {
            continue;
        }
        let Some(ts) = parse_ts(&entry.ts) else {
            continue;
        };
        if ts > now {
            continue;
        }
        if ts >= day_ago {
            last_day += 1;
        }
        if ts >= hour_ago {
            last_hour += 1;
        }
    }

    let mut elapsed_sum = 0u64;
    let mut elapsed_count = 0u64;
    for unit in units {
        if unit.get("status").and_then(|v| v.as_str()) != Some("verified") {
            continue;
        }
        let Some(ms) = unit
            .get("compute")
            .and_then(|c| c.get("elapsedMs"))
            .and_then(|v| v.as_u64())
        else {
            continue;
        };
        if ms == 0 {
            continue;
        }
        elapsed_sum = elapsed_sum.saturating_add(ms);
        elapsed_count += 1;
    }
    let average_ms = if elapsed_count > 0 {
        Some(elapsed_sum / elapsed_count)
    } else {
        None
    };

    json!({
        "verifiedLastHour": last_hour,
        "verifiedLast24Hours": last_day,
        "averageSliceMs": average_ms,
        "averageSliceCount": elapsed_count,
        "hasVerifiedWork": last_day > 0 || elapsed_count > 0,
    })
}

fn parse_ts(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|ts| ts.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::LedgerEntry;
    use serde_json::json;

    fn entry(kind: &str, ts: &str) -> LedgerEntry {
        LedgerEntry {
            seq: 1,
            ts: ts.into(),
            kind: kind.into(),
            payload: json!({}),
            prev_hash: String::new(),
            hash: String::new(),
        }
    }

    #[test]
    fn counts_verified_slices_in_rolling_windows() {
        let now = DateTime::parse_from_rfc3339("2027-01-02T12:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        let ledger = vec![
            entry("unit_verified", "2027-01-02T11:30:00.000Z"),
            entry("unit_verified", "2027-01-02T10:00:00.000Z"),
            entry("unit_verified", "2027-01-01T13:00:00.000Z"),
            entry("unit_verified", "2027-01-01T11:00:00.000Z"),
            entry("unit_returned", "2027-01-02T11:45:00.000Z"),
        ];
        let units = vec![
            json!({"status": "verified", "compute": {"elapsedMs": 120_000}}),
            json!({"status": "verified", "compute": {"elapsedMs": 180_000}}),
            json!({"status": "unverified", "compute": {"elapsedMs": 10_000}}),
        ];
        let snap = snapshot_at(&ledger, &units, now);
        assert_eq!(snap["verifiedLastHour"], 1);
        assert_eq!(snap["verifiedLast24Hours"], 3);
        assert_eq!(snap["averageSliceMs"], 150_000);
        assert_eq!(snap["averageSliceCount"], 2);
        assert_eq!(snap["hasVerifiedWork"], true);
    }

    #[test]
    fn empty_history_has_no_average() {
        let now = Utc::now();
        let snap = snapshot_at(&[], &[], now);
        assert_eq!(snap["verifiedLastHour"], 0);
        assert_eq!(snap["verifiedLast24Hours"], 0);
        assert!(snap["averageSliceMs"].is_null());
        assert_eq!(snap["hasVerifiedWork"], false);
    }
}
