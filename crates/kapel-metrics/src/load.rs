//! Device load: the share of a time window each device spent running agents (R-105).

use crate::MetricValue;
use std::collections::BTreeMap;

/// One run on a device: when it started and, if it has ended, when it finished (ms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpan {
    pub device: String,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
}

/// Busy time of each device in the half-open window `[from_ms, to_ms)`; an open span ends at `to_ms`, overlaps count once, an empty window gives an empty map.
pub fn device_load(spans: &[RunSpan], from_ms: u64, to_ms: u64) -> BTreeMap<String, MetricValue> {
    let mut per_device: BTreeMap<&str, Vec<(u64, u64)>> = BTreeMap::new();
    if from_ms >= to_ms {
        return BTreeMap::new();
    }
    for span in spans {
        let start = span.started_ms.max(from_ms);
        let end = span.finished_ms.unwrap_or(to_ms).min(to_ms);
        let list = per_device.entry(span.device.as_str()).or_default();
        if start < end {
            list.push((start, end));
        }
    }
    per_device
        .into_iter()
        .map(|(device, mut list)| {
            list.sort_unstable();
            let mut busy = 0;
            let mut covered = from_ms;
            for (start, end) in list {
                let start = start.max(covered);
                if end > start {
                    busy += end - start;
                    covered = end;
                }
            }
            (
                device.to_string(),
                MetricValue::Share {
                    part: busy,
                    whole: to_ms - from_ms,
                },
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(device: &str, started_ms: u64, finished_ms: Option<u64>) -> RunSpan {
        RunSpan {
            device: device.to_string(),
            started_ms,
            finished_ms,
        }
    }

    fn busy(map: &BTreeMap<String, MetricValue>, device: &str) -> Option<MetricValue> {
        map.get(device).copied()
    }

    #[test]
    fn one_span_gives_its_share() {
        let map = device_load(&[span("a", 10, Some(50))], 0, 100);
        assert_eq!(busy(&map, "a"), Some(MetricValue::Share { part: 40, whole: 100 }));
        assert_eq!(busy(&map, "a").and_then(|v| v.ratio()), Some(0.4));
    }

    #[test]
    fn overlapping_spans_count_once() {
        let spans = [span("a", 0, Some(30)), span("a", 20, Some(50))];
        let map = device_load(&spans, 0, 100);
        assert_eq!(busy(&map, "a"), Some(MetricValue::Share { part: 50, whole: 100 }));
    }

    #[test]
    fn open_span_closes_at_window_end() {
        let map = device_load(&[span("a", 70, None)], 0, 100);
        assert_eq!(busy(&map, "a"), Some(MetricValue::Share { part: 30, whole: 100 }));
    }

    #[test]
    fn span_partly_outside_is_clipped() {
        let spans = [
            span("a", 0, Some(30)),
            span("b", 90, Some(200)),
            span("c", 200, Some(300)),
        ];
        let map = device_load(&spans, 20, 100);
        assert_eq!(busy(&map, "a"), Some(MetricValue::Share { part: 10, whole: 80 }));
        assert_eq!(busy(&map, "b"), Some(MetricValue::Share { part: 10, whole: 80 }));
        assert_eq!(busy(&map, "c"), Some(MetricValue::Share { part: 0, whole: 80 }));
    }

    #[test]
    fn devices_do_not_mix() {
        let spans = [span("a", 0, Some(40)), span("b", 0, Some(10))];
        let map = device_load(&spans, 0, 100);
        assert_eq!(busy(&map, "a"), Some(MetricValue::Share { part: 40, whole: 100 }));
        assert_eq!(busy(&map, "b"), Some(MetricValue::Share { part: 10, whole: 100 }));
    }

    #[test]
    fn empty_window_gives_empty_map() {
        assert!(device_load(&[span("a", 0, Some(10))], 50, 50).is_empty());
        assert!(device_load(&[span("a", 0, Some(10))], 60, 50).is_empty());
    }
}
