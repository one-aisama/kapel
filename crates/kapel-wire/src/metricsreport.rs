//! Metrics report core: twelve journal metrics computed with the kapel-metrics functions (R-105).

use kapel_journal::Recorded;
use kapel_metrics::{CostRole, TokenRecord, unit_cost, unmerged_run_share};
use kapel_metrics::{
    EventView, LoadedRules, MetricId, MetricValue, Window, attempts_per_unit, check_counts, code_map_staleness,
    codemap_times, context_size, context_sizes, device_load, did_not_help_share, failed_release_share, finished_runs,
    green_share, guard_triggers, items_without_parent, loaded_rules, mean_recovery, overall_did_not_help,
    owner_appeals, plan_growth, plan_volatility, project_share, release_metrics, rework_share, rule_violations,
    rules_loaded, run_spans, run_times, short_run_waiting, tests_out_of_gate, violated_rules, waiting_per_unit,
};
use std::collections::{BTreeMap, BTreeSet};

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

/// The cost row: tokens per merged unit by role and the share of runs without a merge. Merged units are those with a
/// `merged` status event, sub-centers are the owners of `subcenter_scope` events, a token record is a `tokens_used`
/// event; one of a center or sub-center with no unit is overhead of its project.
fn cost_rows(events: &[Recorded]) -> Vec<MetricRow> {
    let views: Vec<_> = events.iter().map(Recorded::event).collect();
    let units_of = |kind: &str, status: Option<&str>| -> Vec<(String, String)> {
        let of_kind = views.iter().filter(|e| e.kind == kind);
        let of_status = of_kind.filter(|e| status.is_none_or(|s| e.data.as_ref().is_some_and(|d| d["status"] == s)));
        of_status
            .filter_map(|e| Some((e.project.clone(), e.unit.clone()?)))
            .collect()
    };
    let merged: BTreeSet<_> = units_of("status", Some("merged")).into_iter().collect();
    let subcenters = views
        .iter()
        .filter(|e| e.kind == "subcenter_scope")
        .filter_map(|e| Some(e.data.as_ref()?.get("owner")?.as_str()?.to_string()))
        .collect();
    let records: Vec<TokenRecord> = views
        .iter()
        .filter(|e| e.kind == "tokens_used")
        .filter_map(|e| {
            let tokens = e.data.as_ref()?.get("tokens")?.as_u64()?;
            Some(TokenRecord {
                project: e.project.clone(),
                unit: e.unit.clone(),
                role: e.who.role,
                tokens,
                session: e.who.session.clone(),
            })
        })
        .collect();
    let cost = unit_cost(&records, &merged, &subcenters);
    let by_role = [
        ("center", CostRole::Center),
        ("sub_center", CostRole::SubCenter),
        ("executor", CostRole::Executor),
        ("reviewer", CostRole::Reviewer),
        ("other", CostRole::Other),
    ];
    let mut values: Vec<(String, MetricValue)> = by_role
        .into_iter()
        .map(|(name, role)| {
            (
                name,
                cost.per_merged_unit(role)
                    .map_or(MetricValue::NoData, MetricValue::Number),
            )
        })
        .map(|(name, value)| (name.to_string(), value))
        .collect();
    values.push((
        "unmerged_runs".into(),
        unmerged_run_share(&units_of("run_finished", None), &merged),
    ));
    if events.is_empty() {
        return vec![single(MetricId::UnitCost, MetricValue::NoData)];
    }
    vec![row(MetricId::UnitCost, values)]
}

/// The three rows of R-153; the untested share needs the main branch files, so the journal cannot check it.
fn release_rows(events: &[Recorded], project: &str, now_ms: u64) -> Vec<MetricRow> {
    let own: Vec<Recorded> = events
        .iter()
        .filter(|r| r.event().project == project)
        .cloned()
        .collect();
    let metrics = release_metrics(&own, now_ms);
    let channels = |id, map: BTreeMap<&str, MetricValue>| {
        if map.is_empty() {
            return single(id, MetricValue::NoData);
        }
        row(id, map.into_iter().map(|(k, v)| (k.to_string(), v)))
    };
    let untested = if events.is_empty() {
        MetricValue::NoData
    } else {
        MetricValue::NotChecked
    };
    vec![
        channels(MetricId::CommitToRelease, metrics.time_to_release),
        channels(MetricId::ReleasesPerPeriod, metrics.releases),
        single(MetricId::UntestedRequirementShare, untested),
    ]
}

/// All twenty-four metrics of R-105 and R-153, one row per `MetricId` in the order of `MetricId::ALL`.
pub fn report(
    events: &[Recorded],
    project: &str,
    now_ms: u64,
    short_limit_secs: u64,
    window: Window,
    all_rules: &[String],
) -> Vec<MetricRow> {
    let mut rows = report_core(events, now_ms, short_limit_secs, window);
    rows.extend(report_rest(events, project, now_ms, all_rules));
    rows.extend(cost_rows(events));
    rows.extend(release_rows(events, project, now_ms));
    let out = if events.is_empty() {
        MetricValue::NoData
    } else {
        MetricValue::Number(tests_out_of_gate(events) as f64)
    };
    rows.push(single(MetricId::TestsOutOfGate, out));
    MetricId::ALL
        .iter()
        .filter_map(|id| rows.iter().find(|r| r.id == *id).cloned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::{record_answer, record_item};
    use crate::testdir::TestDir;
    use crate::versions::RESTORED;
    use kapel_core::core::Core;
    use kapel_journal::{Event, Journal, read_all};
    use kapel_word::{Inbox, InboxItem, Origin, WordRecorder};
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
        let kind = |k: &str| ev(k, json!({}));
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
                kind("snapshot_green"),
                kind("snapshot_red"),
                main("green"),
                kind("version_released"),
                kind("version_released"),
                kind(RESTORED),
                plan("added", ""),
                plan("added", "R-1"),
                plan("removed", ""),
                plan("changed", ""),
                ev("inbox_item_added", json!({})),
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
    fn an_inbox_item_is_one_appeal_and_its_answer_is_none() -> Result<(), Box<dyn Error>> {
        let dir = TestDir::new("metricsreport", "appeal")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let options = vec!["a".to_string(), "b".to_string()];
        let item = InboxItem::question("q", "p", "Which?", "U-1", options, 0, Some("U-1".into()));
        let item = item.map_err(|e| format!("{e:?}"))?;
        record_item(&mut core, &item)?;
        let mut inbox = Inbox::default();
        inbox.add(item).map_err(|e| format!("{e:?}"))?;
        let origin = Origin::OwnerPanel { panel: "main".into() };
        let mut words = WordRecorder::new();
        let answer = inbox.answer("q", origin, Some(0), "a".into(), 5, None, None, &mut words);
        record_answer(&mut core, &answer.map_err(|e| format!("{e:?}"))?)?;
        let rows = report_core(core.events_after(0), u64::MAX, 3600, ALL);
        assert_eq!(value(&rows, MetricId::OwnerAppeals, ""), Some(MetricValue::Number(1.0)));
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
        let merges = written("merges", vec![ev("main_move_started", json!({}))])?;
        let rows = report_core(&merges, 1000, 3600, ALL);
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

    #[test]
    fn cost_by_role_and_the_unmerged_share() -> Result<(), Box<dyn Error>> {
        let tokens = |unit: &str, role: &str, n: u64, session: &str| {
            let mut e = ev("tokens_used", json!({"unit": unit, "data": {"tokens": n}}));
            e["who"] = json!({"role": role, "session": session});
            e
        };
        let run = |unit: &str| ev("run_finished", json!({"unit": unit, "run": "r"}));
        let merged = ev("status", json!({"unit": "U-1", "data": {"status": "merged"}}));
        let recs = written(
            "cost",
            vec![
                ev("subcenter_scope", json!({"data": {"owner": "7"}})),
                tokens("U-1", "executor", 1000, "1"),
                tokens("U-1", "center", 40, "7"),
                tokens("U-1", "center", 10, "2"),
                tokens("U-2", "executor", 500, "1"),
                merged,
                run("U-1"),
                run("U-2"),
                ev("test_quarantined", json!({"data": {"test": "t", "on": true}})),
            ],
        )?;
        let rows = report(&recs, "p", 1000, 3600, ALL, &[]);
        let num = |n: f64| Some(MetricValue::Number(n));
        assert_eq!(value(&rows, MetricId::UnitCost, "executor"), num(1000.0));
        assert_eq!(value(&rows, MetricId::UnitCost, "sub_center"), num(40.0));
        assert_eq!(value(&rows, MetricId::UnitCost, "center"), num(10.0));
        assert_eq!(value(&rows, MetricId::UnitCost, "reviewer"), num(0.0));
        let share = Some(MetricValue::Share { part: 1, whole: 2 });
        assert_eq!(value(&rows, MetricId::UnitCost, "unmerged_runs"), share);
        assert_eq!(value(&rows, MetricId::TestsOutOfGate, ""), num(1.0));
        let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, MetricId::ALL);
        Ok(())
    }

    #[test]
    fn same_unit_id_in_two_projects_does_not_mix() -> Result<(), Box<dyn Error>> {
        let in_project = |project: &str, mut e: Value| {
            e["project"] = project.into();
            e
        };
        let tokens = ev("tokens_used", json!({"unit": "U-1", "data": {"tokens": 100}}));
        let run = ev("run_finished", json!({"unit": "U-1", "run": "r"}));
        let merged = ev("status", json!({"unit": "U-1", "data": {"status": "merged"}}));
        let mut events = vec![in_project("q", merged)];
        for e in [tokens, run] {
            events.extend([in_project("p", e.clone()), in_project("q", e)]);
        }
        let rows = report(&written("mix", events)?, "p", 1000, 3600, ALL, &[]);
        let num = Some(MetricValue::Number(100.0));
        assert_eq!(value(&rows, MetricId::UnitCost, "other"), num);
        let share = Some(MetricValue::Share { part: 1, whole: 2 });
        assert_eq!(value(&rows, MetricId::UnitCost, "unmerged_runs"), share);
        Ok(())
    }

    #[test]
    fn center_overhead_with_no_unit_counts_in_its_own_project() -> Result<(), Box<dyn Error>> {
        let tokens = |project: &str, role: &str, n: u64, session: &str| {
            let who = json!({"role": role, "session": session});
            ev(
                "tokens_used",
                json!({"project": project, "who": who, "data": {"tokens": n}}),
            )
        };
        let merged = |unit: &str| ev("status", json!({"unit": unit, "data": {"status": "merged"}}));
        let recs = written(
            "overhead",
            vec![
                ev("subcenter_scope", json!({"data": {"owner": "7"}})),
                tokens("p", "center", 30, "1"),
                tokens("p", "center", 8, "7"),
                tokens("p", "executor", 500, "2"),
                tokens("q", "center", 900, "3"),
                merged("U-1"),
                merged("U-2"),
            ],
        )?;
        let rows = report(&recs, "p", 1000, 3600, ALL, &[]);
        let num = |n: f64| Some(MetricValue::Number(n));
        assert_eq!(value(&rows, MetricId::UnitCost, "center"), num(15.0));
        assert_eq!(value(&rows, MetricId::UnitCost, "sub_center"), num(4.0));
        assert_eq!(value(&rows, MetricId::UnitCost, "executor"), num(0.0));
        Ok(())
    }

    #[test]
    fn release_rows_are_per_channel_and_the_untested_share_is_not_checked() -> Result<(), Box<dyn Error>> {
        let work = |unit: &str| ev("work", json!({"unit": unit, "commit": "a"}));
        let green = |unit: &str| ev("snapshot_green", json!({"commit": "m", "data": {"units": [unit]}}));
        let publish = ev(
            "version_published",
            json!({"data": {"version": "0.1.0", "commit": "m"}}),
        );
        let release = ev("version_released", json!({"data": {"version": "0.1.0"}}));
        let other = |mut e: Value| {
            e["project"] = "q".into();
            e
        };
        let recs = written(
            "releases",
            vec![
                other(work("U-1")),
                work("U-1"),
                green("U-1"),
                publish.clone(),
                release.clone(),
                other(work("U-2")),
                other(green("U-2")),
                other(publish),
                other(release),
            ],
        )?;
        let at = |i: usize| recs.get(i).map_or(0, Recorded::at_ms);
        let rows = report(&recs, "p", at(8) + 1, 3600, ALL, &[]);
        let num = |n: u64| Some(MetricValue::Number(n as f64));
        assert_eq!(value(&rows, MetricId::CommitToRelease, "fast"), num(at(3) - at(1)));
        assert_eq!(value(&rows, MetricId::ReleasesPerPeriod, "fast"), num(1));
        assert_eq!(value(&rows, MetricId::CommitToRelease, "stable"), num(at(4) - at(1)));
        assert_eq!(value(&rows, MetricId::ReleasesPerPeriod, "stable"), num(1));
        let untested = value(&rows, MetricId::UntestedRequirementShare, "");
        assert_eq!(untested, Some(MetricValue::NotChecked));
        Ok(())
    }

    #[test]
    fn empty_journal_gives_one_no_data_row_per_metric() {
        let rows = report(&[], "p", 1000, 3600, ALL, &[]);
        let ids: Vec<_> = rows.iter().map(|r| r.id).collect();
        assert_eq!(ids, MetricId::ALL);
        assert!(rows.iter().all(|r| r.values.get("") == Some(&MetricValue::NoData)));
    }
}
