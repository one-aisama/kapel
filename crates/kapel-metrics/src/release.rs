//! Time from the first commit of a unit to its release per channel, and releases per period (R-153).

use crate::MetricValue;
use crate::datafield::text_field;
use crate::kind::{SNAPSHOT_GREEN, VERSION_PUBLISHED, VERSION_RELEASED};
use kapel_journal::Recorded;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};

const PERIOD_MS: u64 = 30 * 24 * 60 * 60 * 1000;

/// Release metrics keyed by channel, `fast` and `stable`; a channel with no data is absent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReleaseMetrics {
    /// Mean milliseconds from the first commit of a unit (its earliest event with a commit) to the first release
    /// in the channel that holds it, over the units with a known first commit.
    pub time_to_release: BTreeMap<&'static str, MetricValue>,
    /// Number of releases in the channel in the 30 days before `now_ms`.
    pub releases: BTreeMap<&'static str, MetricValue>,
}

/// Release metrics from the events of ONE project, in journal order.
pub fn release_metrics(events: &[Recorded], now_ms: u64) -> ReleaseMetrics {
    let mut first_commit: HashMap<&str, u64> = HashMap::new();
    let mut green: HashMap<&str, Vec<&str>> = HashMap::new();
    // Published versions with their units, in publication order.
    let mut published: Vec<(&str, Vec<&str>)> = Vec::new();
    let mut held: [HashSet<&str>; 2] = Default::default();
    let mut waits: [Vec<u64>; 2] = Default::default();
    let mut counts = [0u64; 2];
    for recorded in events {
        let event = recorded.event();
        let at = recorded.at_ms();
        if let (Some(unit), Some(_)) = (&event.unit, &event.commit) {
            first_commit.entry(unit).or_insert(at);
        }
        let (channel, units) = match event.kind.as_str() {
            SNAPSHOT_GREEN => {
                let list = event.data.as_ref().and_then(|data| data.get("units")?.as_array());
                if let (Some(commit), Some(list)) = (&event.commit, list) {
                    green.insert(commit, list.iter().filter_map(Value::as_str).collect());
                }
                continue;
            }
            VERSION_PUBLISHED => {
                let commit = text_field(recorded, "commit");
                let units = commit.and_then(|c| green.get(c)).cloned().unwrap_or_default();
                if let Some(version) = text_field(recorded, "version") {
                    published.push((version, units.clone()));
                }
                (0, units)
            }
            VERSION_RELEASED => {
                let version = text_field(recorded, "version");
                let end = published.iter().position(|(v, _)| Some(*v) == version);
                let up_to = published.iter().take(end.map_or(0, |i| i + 1));
                (1, up_to.flat_map(|(_, units)| units.iter().copied()).collect())
            }
            _ => continue,
        };
        if (now_ms.saturating_sub(PERIOD_MS)..=now_ms).contains(&at) {
            counts[channel] += 1;
        }
        for unit in units {
            if held[channel].insert(unit)
                && let Some(first) = first_commit.get(unit)
            {
                waits[channel].push(at.saturating_sub(*first));
            }
        }
    }
    let mut metrics = ReleaseMetrics::default();
    for ((name, waits), count) in ["fast", "stable"].into_iter().zip(waits).zip(counts) {
        if !waits.is_empty() {
            let mean = waits.iter().sum::<u64>() as f64 / waits.len() as f64;
            metrics.time_to_release.insert(name, MetricValue::Number(mean));
        }
        if count > 0 {
            metrics.releases.insert(name, MetricValue::Number(count as f64));
        }
    }
    metrics
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testjournal::appended;
    use serde_json::json;

    fn event(kind: &str, unit: Option<&str>, commit: Option<&str>, data: Value) -> Value {
        json!({"kind": kind, "project": "p", "unit": unit, "commit": commit, "data": data, "who": {"role": "program"}})
    }

    #[test]
    fn two_released_units_match_the_reference() {
        let green = |commit, unit| event(SNAPSHOT_GREEN, None, Some(commit), json!({"units": [unit]}));
        let publish = |version, commit| {
            let data = json!({"version": version, "commit": commit});
            event(VERSION_PUBLISHED, None, None, data)
        };
        let release = |version| event(VERSION_RELEASED, None, None, json!({"version": version}));
        let events = appended(
            "release-two",
            vec![
                event("work", Some("U-1"), Some("a"), json!({})),
                event("work", Some("U-2"), Some("b"), json!({})),
                event("work", Some("U-1"), Some("c"), json!({})),
                green("m1", "U-1"),
                publish("0.1.0", "m1"),
                green("m2", "U-2"),
                publish("0.1.1", "m2"),
                release("0.1.0"),
                release("0.1.1"),
            ],
        );
        let at: Vec<u64> = events.iter().map(Recorded::at_ms).collect();
        let mean = |one: usize, two: usize| MetricValue::Number((at[one] - at[0] + at[two] - at[1]) as f64 / 2.0);
        let metrics = release_metrics(&events, at[8] + 1);
        let times = BTreeMap::from([("fast", mean(4, 6)), ("stable", mean(7, 8))]);
        assert_eq!(metrics.time_to_release, times);
        let two = MetricValue::Number(2.0);
        assert_eq!(metrics.releases, BTreeMap::from([("fast", two), ("stable", two)]));
        assert!(release_metrics(&events, at[8] + PERIOD_MS + 1).releases.is_empty());
        assert_eq!(release_metrics(&[], at[8]), ReleaseMetrics::default());
        // A release at exactly `now_ms` is counted; a window holding only some releases counts only them.
        assert_eq!(release_metrics(&events, at[8]).releases, metrics.releases);
        let partial = release_metrics(&events, at[6] + PERIOD_MS).releases;
        let one = MetricValue::Number(1.0);
        assert_eq!(partial, BTreeMap::from([("fast", one), ("stable", two)]));
        // A stable release that skips a published version counts the units of that version too.
        let skipping = appended(
            "release-skip",
            vec![
                event("work", Some("U-1"), Some("a"), json!({})),
                event("work", Some("U-2"), Some("b"), json!({})),
                green("m1", "U-1"),
                publish("0.1.0", "m1"),
                green("m2", "U-2"),
                publish("0.1.1", "m2"),
                release("0.1.1"),
            ],
        );
        let at: Vec<u64> = skipping.iter().map(Recorded::at_ms).collect();
        let both = MetricValue::Number((at[6] - at[0] + at[6] - at[1]) as f64 / 2.0);
        let skipped = release_metrics(&skipping, at[6]);
        assert_eq!(skipped.time_to_release.get("stable"), Some(&both));
    }
}
