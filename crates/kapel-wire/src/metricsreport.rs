//! Metrics report core: twelve journal metrics computed with the kapel-metrics functions (R-105).

use kapel_journal::Recorded;
use kapel_metrics::{
    EventView, LoadedRules, MetricId, MetricValue, Window, attempts_per_unit, check_counts, code_map_staleness,
    codemap_times, context_size, context_sizes, device_load, did_not_help_share, failed_release_share, finished_runs,
    green_share, guard_triggers, items_without_parent, loaded_rules, mean_recovery, overall_did_not_help,
    owner_appeals, plan_growth, plan_volatility, project_share, rework_share, rule_violations, rules_loaded, run_spans,
    run_times, short_run_waiting, violated_rules, waiting_per_unit,
};
use std::collections::BTreeMap;

/// One metric with its values: the key is empty for a single value, else the unit, device, project, check or role.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricRow {
    pub id: MetricId,
    pub values: BTreeMap<String, MetricValue>,
}

fn row(id: MetricId, values: impl IntoIterator<Item = (String, MetricValue)>) -> MetricRow {
    MetricRow {
        id,
        values: values.into_iter().collect(),
    }
}

fn single(id: MetricId, value: MetricValue) -> MetricRow {
    row(id, [(String::new(), value)])
}

/// The twelve metrics of the unit, from the journal events only; an empty journal gives `NoData` rows.
pub fn report_core(events: &[Recorded], now_ms: u64, short_limit_secs: u64, window: Window) -> Vec<MetricRow> {
    let views: Vec<EventView> = events.iter().map(EventView::from).collect();
    let count = |n: u64| MetricValue::Number(n as f64);
    let per_unit = |id, map: BTreeMap<String, f64>| row(id, map.into_iter().map(|(k, v)| (k, MetricValue::Number(v))));
    let key = |(project, unit): (String, String)| format!("{project}/{unit}");
    let waits = waiting_per_unit(&views, now_ms)
        .into_iter()
        .map(|(k, v)| (key(k), v as f64));
    let repeats = attempts_per_unit(&views)
        .into_iter()
        .map(|(k, v)| (key(k), f64::from(v)));
    let short = short_run_waiting(&run_times(events), short_limit_secs.saturating_mul(1000));
    let rows = vec![
        per_unit(MetricId::UnitWaiting, waits.collect()),
        single(MetricId::ShortRunWaiting, short),
        per_unit(MetricId::Repeats, repeats.collect()),
        single(MetricId::ReworkShare, rework_share(&views)),
        single(MetricId::MainGreenShare, green_share(&views, now_ms)),
        single(MetricId::FailedReleaseShare, failed_release_share(&views)),
        single(MetricId::RecoveryTime, mean_recovery(&views)),
        single(MetricId::PlanVolatility, plan_volatility(&views, window)),
        single(MetricId::ItemsWithoutParent, count(items_without_parent(&views))),
        single(
            MetricId::PlanGrowth,
            MetricValue::Number(plan_growth(&views, window) as f64),
        ),
        single(MetricId::OwnerAppeals, count(owner_appeals(&views, window))),
        single(MetricId::GuardTriggers, count(guard_triggers(&views, window))),
    ];
    rows.into_iter()
        .map(|r| match (events.is_empty(), r.values.is_empty()) {
            (false, false) => r,
            _ => single(r.id, MetricValue::NoData),
        })
        .collect()
}

/// The seven remaining non-cost metrics of R-105; an empty journal gives `NoData` rows.
pub fn report_rest(events: &[Recorded], project: &str, now_ms: u64, all_rules: &[String]) -> Vec<MetricRow> {
    let at = |r: Option<&Recorded>| r.map_or(0, Recorded::at_ms);
    let load = device_load(&run_spans(events), at(events.first()), at(events.last()));
    let times = codemap_times(events, project);
    let counts = check_counts(events);
    let mut helped = did_not_help_share(&counts);
    helped.insert(String::new(), overall_did_not_help(&counts));
    let violations = rule_violations(&violated_rules(events));
    let loaded = loaded_rules(&rules_loaded(events)).into_iter().map(|(session, l)| {
        let value = match l {
            LoadedRules::Rules(set) => MetricValue::Share {
                part: all_rules.iter().filter(|r| set.contains(*r)).count() as u64,
                whole: all_rules.len() as u64,
            },
            LoadedRules::NoData => MetricValue::NoData,
        };
        (session, value)
    });
    let numbers = |map: BTreeMap<String, u64>| map.into_iter().map(|(k, v)| (k, MetricValue::Number(v as f64)));
    let rows = vec![
        row(MetricId::DeviceLoad, load),
        row(MetricId::ProjectShare, project_share(&finished_runs(events))),
        single(
            MetricId::CodeMapFreshness,
            code_map_staleness(&times.built_ms, &times.merged_ms, now_ms),
        ),
        row(MetricId::DidNotHelpShare, helped),
        row(MetricId::RuleViolations, numbers(violations)),
        row(MetricId::LoadedRules, loaded),
        row(MetricId::PermanentContextSize, context_size(&context_sizes(events))),
    ];
    rows.into_iter()
        .map(|r| match (events.is_empty(), r.values.is_empty()) {
            (false, false) => r,
            _ => single(r.id, MetricValue::NoData),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_journal::{Event, Journal, read_all};
    use serde_json::{Value, json};
    use std::error::Error;

    const ALL: Window = Window {
        from_ms: 0,
        to_ms: u64::MAX,
    };

    fn ev(kind: &str, extra: Value) -> Value {
        let mut e = json!({"kind": kind, "project": "p", "who": {"role": "program"}});
        if let (Some(o), Some(x)) = (e.as_object_mut(), extra.as_object()) {
            o.extend(x.clone());
        }
        e
    }

    fn written(name: &str, events: Vec<Value>) -> Result<Vec<Recorded>, Box<dyn Error>> {
        let dir = TestDir::new("metricsreport", name)?;
        let path = dir.join("journal.jsonl");
        let mut journal = Journal::open(&path)?;
        for (seq, mut e) in (1u64..).zip(events) {
            e["seq"] = seq.into();
            std::thread::sleep(std::time::Duration::from_millis(2));
            journal.append(serde_json::from_value::<Event>(e)?)?;
        }
        Ok(read_all(&path)?.events)
    }

    fn value(rows: &[MetricRow], id: MetricId, key: &str) -> Option<MetricValue> {
        rows.iter().find(|r| r.id == id)?.values.get(key).copied()
    }

    fn status(s: &str) -> Value {
        ev("status", json!({"unit": "U-1", "data": {"status": s}}))
    }

    fn finished(outcome: &str) -> Value {
        ev("run_finished", json!({"unit": "U-1", "run": "r1", "outcome": outcome}))
    }

    fn plan(change: &str, parent: &str) -> Value {
        ev("plan_change", json!({"data": {"change": change, "parent": parent}}))
    }

    #[test]
    fn reference_values_of_the_twelve_metrics() -> Result<(), Box<dyn Error>> {
        let main = |s: &str| ev("main_state", json!({"data": {"state": s}}));
        let release = |r: &str| ev("release", json!({"data": {"result": r}}));
        let recs = written(
            "reference",
            vec![
                status("waits_slot"),
                status("running"),
                ev("run_queued", json!({"run": "r1"})),
                ev("run_started", json!({"run": "r1"})),
                finished("red"),
                status("at_gate"),
                status("running"),
                finished("green"),
                main("green"),
                main("red"),
                main("green"),
                release("ok"),
                release("failed"),
                plan("added", ""),
                plan("added", "R-1"),
                plan("removed", ""),
                plan("changed", ""),
                ev("owner_appeal", json!({})),
                ev("guard_trigger", json!({})),
            ],
        )?;
        let at = |i: usize| recs.get(i).map_or(0, Recorded::at_ms);
        let now = at(recs.len() - 1) + 1000;
        let rows = report_core(&recs, now, 3600, ALL);
        let get = |id| value(&rows, id, "");
        let num = |n: u64| Some(MetricValue::Number(n as f64));
        let share = |part, whole| Some(MetricValue::Share { part, whole });
        assert_eq!(value(&rows, MetricId::UnitWaiting, "p/U-1"), num(at(1) - at(0)));
        assert_eq!(get(MetricId::ShortRunWaiting), num(at(3) - at(2)));
        assert_eq!(value(&rows, MetricId::Repeats, "p/U-1"), num(2));
        assert_eq!(get(MetricId::ReworkShare), share(1, 1));
        let green = (at(9) - at(8)) + (now - at(10));
        assert_eq!(get(MetricId::MainGreenShare), share(green, green + at(10) - at(9)));
        assert_eq!(get(MetricId::FailedReleaseShare), share(1, 2));
        assert_eq!(get(MetricId::RecoveryTime), num(at(10) - at(9)));
        assert_eq!(get(MetricId::PlanVolatility), share(2, 4));
        assert_eq!(get(MetricId::PlanGrowth), num(1));
        assert_eq!(get(MetricId::ItemsWithoutParent), num(1));
        assert_eq!(get(MetricId::OwnerAppeals), num(1));
        assert_eq!(get(MetricId::GuardTriggers), num(1));
        Ok(())
    }

    #[test]
    fn unknown_main_state_is_not_checked() -> Result<(), Box<dyn Error>> {
        let main = |s: &str| ev("main_state", json!({"data": {"state": s}}));
        let recs = written("unknown", vec![main("green"), main("unknown")])?;
        let now = recs.last().map_or(0, Recorded::at_ms) + 1000;
        let rows = report_core(&recs, now, 3600, ALL);
        assert_eq!(
            value(&rows, MetricId::MainGreenShare, ""),
            Some(MetricValue::NotChecked)
        );
        Ok(())
    }

    #[test]
    fn projects_sharing_a_unit_id_get_separate_rows() -> Result<(), Box<dyn Error>> {
        let unit = |project: &str, status: &str| {
            ev(
                "status",
                json!({"project": project, "unit": "U-1", "data": {"status": status}}),
            )
        };
        let run = |project: &str| {
            ev(
                "run_finished",
                json!({"project": project, "unit": "U-1", "outcome": "green"}),
            )
        };
        let events = vec![
            unit("a", "waits_slot"),
            unit("b", "running"),
            run("a"),
            run("b"),
            run("b"),
        ];
        let recs = written("sameunit", events)?;
        let rows = report_core(&recs, recs.last().map_or(0, Recorded::at_ms) + 1000, 3600, ALL);
        let number = |id, key: &str| match value(&rows, id, key) {
            Some(MetricValue::Number(n)) => Some(n),
            _ => None,
        };
        assert_eq!(number(MetricId::Repeats, "a/U-1"), Some(1.0));
        assert_eq!(number(MetricId::Repeats, "b/U-1"), Some(2.0));
        assert!(number(MetricId::UnitWaiting, "a/U-1").is_some_and(|n| n > 0.0));
        assert_eq!(number(MetricId::UnitWaiting, "b/U-1"), None);
        assert_eq!(number(MetricId::Repeats, "p/U-1"), None);
        Ok(())
    }

    #[test]
    fn empty_journal_gives_no_data_rows() {
        let rows = report_core(&[], 1000, 3600, ALL);
        assert_eq!(rows.len(), 12);
        assert!(rows.iter().all(|r| r.values.get("") == Some(&MetricValue::NoData)));
    }

    #[test]
    fn reference_values_of_the_remaining_metrics() -> Result<(), Box<dyn Error>> {
        let run = |kind: &str, unit: &str, p: &str| {
            ev(kind, json!({"unit": unit, "run": "r1", "device": "d1", "project": p}))
        };
        let mut started = ev("session_started", json!({"data": {"context_chars": 100}}));
        started["who"] = json!({"role": "center", "session": "s9"});
        let mut loaded = ev("rules_loaded", json!({"data": {"rules": ["a"]}}));
        loaded["who"] = json!({"role": "executor", "session": "s1"});
        let recs = written(
            "rest",
            vec![
                run("run_started", "U-1", "p"),
                run("run_finished", "U-1", "p"),
                run("run_finished", "U-2", "q"),
                ev("codemap_built", json!({})),
                ev("merge_finished", json!({"unit": "U-1"})),
                ev("check_triggered", json!({"data": {"check": "c"}})),
                ev("check_marked", json!({"data": {"check": "c", "reason": "x"}})),
                ev("rule_violated", json!({"data": {"rule": "a"}})),
                loaded,
                started,
            ],
        )?;
        let at = |i: usize| recs.get(i).map_or(0, Recorded::at_ms);
        let rules = ["a".to_string(), "b".to_string()];
        let rows = report_rest(&recs, "p", at(9), &rules);
        let share = |part, whole| Some(MetricValue::Share { part, whole });
        let num = |n: f64| Some(MetricValue::Number(n));
        assert_eq!(
            value(&rows, MetricId::DeviceLoad, "d1"),
            share(at(1) - at(0), at(9) - at(0))
        );
        assert_eq!(value(&rows, MetricId::ProjectShare, "q"), share(1, 2));
        assert_eq!(value(&rows, MetricId::DidNotHelpShare, "c"), share(1, 1));
        assert_eq!(value(&rows, MetricId::DidNotHelpShare, ""), share(1, 1));
        assert_eq!(value(&rows, MetricId::RuleViolations, "a"), num(1.0));
        assert_eq!(value(&rows, MetricId::LoadedRules, "s1"), share(1, 2));
        assert_eq!(value(&rows, MetricId::PermanentContextSize, "center"), num(100.0));
        assert_eq!(value(&rows, MetricId::CodeMapFreshness, ""), num(1.0));
        Ok(())
    }

    #[test]
    fn empty_journal_gives_no_data_for_the_remaining_metrics() {
        let rows = report_rest(&[], "p", 1000, &[]);
        assert_eq!(rows.len(), 7);
        assert!(rows.iter().all(|r| r.values.get("") == Some(&MetricValue::NoData)));
    }
}
