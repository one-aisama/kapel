//! Device load: the share of a time window each device spent running agents (R-105).

use crate::MetricValue;
use crate::kind::{RUN_FINISHED, RUN_RETURNED, RUN_STARTED, TEST_QUARANTINED};
use kapel_journal::Recorded;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// One run on a device: when it started and, if it has ended, when it finished (ms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSpan {
    pub device: String,
    pub started_ms: u64,
    pub finished_ms: Option<u64>,
}

/// Run spans from the journal, in order of start, keyed by (project, run). Starts and finishes use only envelope fields.
/// A return closes every open span whose run is the decimal text of its `data.run` (u64), at its journal time.
/// Its project is not compared, as it is not the project of the run; if it names a device, only spans there are closed.
/// A return without such a number or without an open match is skipped.
/// A start of a still open key drops the earlier span, whose end is not known, even if the new start has no device.
/// Starts without a run or device, and finishes without an open span, are skipped.
pub fn run_spans(events: &[Recorded]) -> Vec<RunSpan> {
    let mut spans: Vec<Option<RunSpan>> = Vec::new();
    let mut open: HashMap<(&str, &str), usize> = HashMap::new();
    for recorded in events {
        let event = recorded.event();
        if event.kind == RUN_RETURNED {
            let number = event.data.as_ref().and_then(|data| data.get("run"));
            if let Some(returned) = number.and_then(Value::as_u64).map(|n| n.to_string()) {
                let named = event.device.as_deref().filter(|device| !device.is_empty());
                open.retain(|&(_, run), &mut i| {
                    let Some(Some(span)) = spans.get_mut(i) else {
                        return true;
                    };
                    let hit = run == returned && named.is_none_or(|device| device == span.device);
                    if hit {
                        span.finished_ms = Some(recorded.at_ms());
                    }
                    !hit
                });
            }
            continue;
        }
        let Some(run) = event.run.as_deref().filter(|run| !run.is_empty()) else {
            continue;
        };
        let key = (event.project.as_str(), run);
        if event.kind == RUN_STARTED {
            if let Some(earlier) = open.remove(&key).and_then(|i| spans.get_mut(i)) {
                *earlier = None;
            }
            if let Some(device) = event.device.as_deref().filter(|device| !device.is_empty()) {
                open.insert(key, spans.len());
                spans.push(Some(RunSpan {
                    device: device.to_string(),
                    started_ms: recorded.at_ms(),
                    finished_ms: None,
                }));
            }
        } else if event.kind == RUN_FINISHED
            && let Some(Some(span)) = open.remove(&key).and_then(|i| spans.get_mut(i))
        {
            span.finished_ms = Some(recorded.at_ms());
        }
    }
    spans.into_iter().flatten().collect()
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

/// Number of tests out of the gate: those whose last quarantine event, per project, took them out and not back in.
pub fn tests_out_of_gate(events: &[Recorded]) -> u64 {
    let mut out: HashMap<(&str, &str), bool> = HashMap::new();
    for event in events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == TEST_QUARANTINED)
    {
        let data = event.data.as_ref();
        if let (Some(test), Some(on)) = (
            data.and_then(|d| d.get("test")?.as_str()),
            data.and_then(|d| d.get("on")?.as_bool()),
        ) {
            out.insert((event.project.as_str(), test), on);
        }
    }
    out.values().filter(|on| **on).count() as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testjournal::{appended, recorded};
    use serde_json::json;

    fn start(device: &str) -> Value {
        json!({"kind": RUN_STARTED, "project": "p", "run": "7", "device": device, "who": {"role": "program"}})
    }

    fn give_back(device: Option<&str>, data: Value) -> Value {
        json!({"kind": RUN_RETURNED, "project": "other", "device": device, "data": data, "who": {"role": "program"}})
    }

    #[test]
    fn return_closes_the_span_at_its_time() {
        let finish = json!({"kind": RUN_FINISHED, "project": "p", "run": "7", "who": {"role": "program"}});
        for (name, device) in [("load-return", Some("a")), ("load-return-any", None)] {
            let events = appended(
                name,
                vec![start("a"), give_back(device, json!({"run": 7})), finish.clone()],
            );
            let expected = span("a", events[0].at_ms(), Some(events[1].at_ms()));
            assert_eq!(run_spans(&events), [expected]);
        }
    }

    #[test]
    fn start_after_return_keeps_both_spans() {
        let given = vec![start("a"), give_back(Some("a"), json!({"run": 7})), start("b")];
        let events = appended("load-return-again", given);
        let closed = span("a", events[0].at_ms(), Some(events[1].at_ms()));
        assert_eq!(run_spans(&events), [closed, span("b", events[2].at_ms(), None)]);
    }

    #[test]
    fn return_without_a_match_closes_nothing() {
        let given = vec![
            start("a"),
            give_back(Some("b"), json!({"run": 7})),
            give_back(Some("a"), json!({})),
            give_back(Some("a"), json!({"run": "7"})),
            give_back(Some("a"), json!({"run": 8})),
        ];
        let events = appended("load-return-nothing", given);
        assert_eq!(run_spans(&events), [span("a", events[0].at_ms(), None)]);
    }

    #[test]
    fn start_and_finish_give_a_closed_span() {
        let events = recorded(
            "load-closed",
            &[
                (RUN_STARTED, "p", Some("r"), Some("a")),
                (RUN_FINISHED, "p", Some("r"), None),
            ],
        );
        let expected = span("a", events[0].at_ms(), Some(events[1].at_ms()));
        assert_eq!(run_spans(&events), [expected]);
    }

    #[test]
    fn unfinished_run_gives_an_open_span() {
        let events = recorded(
            "load-open",
            &[
                (RUN_STARTED, "p", Some("r"), Some("a")),
                (RUN_FINISHED, "other", Some("r"), None),
            ],
        );
        assert_eq!(run_spans(&events), [span("a", events[0].at_ms(), None)]);
    }

    #[test]
    fn incomplete_start_and_lone_finish_give_nothing() {
        let events = recorded(
            "load-nothing",
            &[
                (RUN_STARTED, "p", Some("r"), None),
                (RUN_STARTED, "p", Some("s"), Some("")),
                (RUN_STARTED, "p", None, Some("a")),
                (RUN_STARTED, "p", Some(""), Some("a")),
                (RUN_FINISHED, "p", Some("t"), Some("a")),
            ],
        );
        let spans = run_spans(&events);
        assert!(spans.is_empty());
        assert!(device_load(&spans, 0, u64::MAX).is_empty());
    }

    #[test]
    fn restart_keeps_only_the_later_span() {
        let events = recorded(
            "load-restart",
            &[
                (RUN_STARTED, "p", Some("r"), Some("a")),
                (RUN_STARTED, "p", Some("r"), Some("b")),
                (RUN_STARTED, "p", Some("s"), Some("a")),
                (RUN_STARTED, "p", Some("s"), None),
                (RUN_FINISHED, "p", Some("s"), None),
            ],
        );
        assert_eq!(run_spans(&events), [span("b", events[1].at_ms(), None)]);
    }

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

    #[test]
    fn released_tests_are_not_out_of_the_gate() {
        let put = |test: &str, on: bool| json!({"kind": TEST_QUARANTINED, "project": "p", "data": {"test": test, "on": on}, "who": {"role": "program"}});
        let events = appended("out-of-gate", vec![put("a", true), put("b", true), put("a", false)]);
        assert_eq!(tests_out_of_gate(&events), 1);
        assert_eq!(tests_out_of_gate(&[]), 0);
    }
}
