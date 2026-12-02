//! The State tab of a project card, folded from the journal (R-127).

use kapel_journal::{Recorded, State};
use kapel_link::ProjectState;
use kapel_link::projects::{ModelTokens, StatusCount};
use kapel_metrics::kind::{RUN_QUEUED, TOKENS_USED};
use kapel_sessions::Registry;
use std::collections::{BTreeMap, BTreeSet};

/// The State tab: active sessions, token use by model and unit counts by status.
pub fn project_state(events: &[Recorded], project: &str, now_ms: u64) -> ProjectState {
    let state = State::from_events(events);
    let queued = events.iter().map(Recorded::event);
    let queued = queued.filter(|e| e.kind == RUN_QUEUED && e.project == project);
    let units: BTreeSet<&str> = queued.filter_map(|e| e.unit.as_deref()).collect();
    let mut counts = BTreeMap::new();
    for status in units.into_iter().filter_map(|unit| state.status_in(project, unit)) {
        let name = serde_json::to_value(status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned));
        *counts.entry(name.unwrap_or_default()).or_insert(0) += 1;
    }
    ProjectState {
        sessions: crate::tree::project_sessions(events, project, now_ms).active,
        tokens: token_sums(events, project),
        units: counts
            .into_iter()
            .map(|(status, count)| StatusCount { status, count })
            .collect(),
    }
}

/// Tokens by model; a model of the project's sessions without a report has None.
pub(crate) fn token_sums(events: &[Recorded], project: &str) -> Vec<ModelTokens> {
    let mut sums: BTreeMap<String, Option<u64>> = BTreeMap::new();
    for e in Registry::from_events(events).list() {
        if e.project == project {
            sums.entry(e.record.model.clone()).or_default();
        }
    }
    let used = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == TOKENS_USED && e.project == project);
    for e in used {
        let model = e
            .who
            .model
            .as_ref()
            .and_then(|m| m.value())
            .map_or("unknown", String::as_str);
        let add = e.data.as_ref().and_then(|d| d["tokens"].as_u64()).unwrap_or(0);
        let sum = sums.entry(model.to_owned()).or_default();
        *sum = Some(sum.unwrap_or(0) + add);
    }
    sums.into_iter()
        .map(|(model, tokens)| ModelTokens { model, tokens })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use serde_json::{Value, json};

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Records an event of `project`, with the unit when given.
    fn put(core: &mut Core, project: &str, kind: &str, unit: Option<&str>, who: Value, data: Value) -> R {
        let mut event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "data": data});
        event["unit"] = unit.map_or(Value::Null, Value::from);
        Ok(core.record(serde_json::from_value(event)?).map(drop)?)
    }

    #[test]
    fn a_project_card_shows_its_own_tokens_and_units_only() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-card-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for (project, number, role, model) in [
            ("p", "1", "center", "opus"),
            ("p", "2", "executor", "sonnet"),
            ("q", "3", "center", "haiku"),
        ] {
            let data = json!({
                "number": number, "device": "d", "folder": "f", "role": role, "model": model,
                "effort": "low", "permissions": "default", "variant": "executor",
                "system": {"name": "web", "package_version": "1"}, "started_by": null,
            });
            let who = json!({"role": role, "session": number});
            put(&mut core, project, "session_created", None, who, data)?;
        }
        let program = json!({"role": "program"});
        let opus = json!({"role": "executor", "model": {"value": "opus"}});
        put(&mut core, "p", "tokens_used", None, opus.clone(), json!({"tokens": 5}))?;
        put(&mut core, "p", "tokens_used", None, opus, json!({"tokens": 7}))?;
        put(
            &mut core,
            "p",
            "tokens_used",
            None,
            program.clone(),
            json!({"tokens": 2}),
        )?;
        put(
            &mut core,
            "q",
            "tokens_used",
            None,
            program.clone(),
            json!({"tokens": 9}),
        )?;
        for (project, unit, status) in [
            ("p", "U-1", "merged"),
            ("p", "U-2", "merged"),
            ("p", "U-3", "running"),
            ("q", "U-4", "running"),
        ] {
            put(&mut core, project, "run_queued", Some(unit), program.clone(), json!({}))?;
            put(
                &mut core,
                project,
                "status",
                Some(unit),
                program.clone(),
                json!({"status": status}),
            )?;
        }
        let state = project_state(&core.events_after(0), "p", 0);
        let tokens = |model: &str, tokens| ModelTokens {
            model: model.into(),
            tokens,
        };
        assert_eq!(state.sessions.len(), 2);
        assert_eq!(
            state.tokens,
            [
                tokens("opus", Some(12)),
                tokens("sonnet", None),
                tokens("unknown", Some(2))
            ]
        );
        let count = |status: &str, count| StatusCount {
            status: status.into(),
            count,
        };
        assert_eq!(state.units, [count("merged", 2), count("running", 1)]);
        Ok(())
    }
}
