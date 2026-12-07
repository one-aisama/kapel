//! The State and Information tabs of a project card, folded from the journal (R-127).

use kapel_journal::event::{HOT_SPOTS_FOUND, HotSpotsFound};
use kapel_journal::{Recorded, State};
use kapel_link::projects::{DeviceFolder, Limit, ModelTokens, StatusCount};
use kapel_link::{HotSpot, NewProject, ProjectInfo, ProjectState};
use kapel_metrics::kind::{RUN_QUEUED, TOKENS_USED};
use kapel_model::Role;
use kapel_sessions::{Entry, Registry};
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

/// The Information tab: folders, center models, token use and the last limit.
pub fn project_info(events: &[Recorded], project: &str, _now_ms: u64) -> ProjectInfo {
    let registry = Registry::from_events(events);
    let own: Vec<&Entry> = registry.list().into_iter().filter(|e| e.project == project).collect();
    let mut created = events.iter().map(Recorded::event);
    let created = created.find(|e| e.kind == "project_created" && e.project == project);
    let created = created.and_then(|e| {
        let mut data = e.data.clone()?;
        // A repository added from the command line also records who added it.
        data.as_object_mut()?.remove("from");
        serde_json::from_value::<NewProject>(data).ok()
    });
    let mut folders: Vec<DeviceFolder> = Vec::new();
    let first = created.iter().flat_map(|new| {
        let primary = (new.device.clone(), new.folder.clone());
        std::iter::once(primary).chain(new.extra_devices.iter().map(|d| (d.device.clone(), d.folder.clone())))
    });
    let seen = own.iter().map(|e| (e.record.device.clone(), e.record.folder.clone()));
    for (device, folder) in first.chain(seen) {
        let folder = DeviceFolder { device, folder };
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    let models: BTreeSet<&str> = own
        .iter()
        .filter(|e| e.record.role == Role::Center)
        .map(|e| e.record.model.as_str())
        .collect();
    let numbers: BTreeSet<&str> = own.iter().map(|e| e.record.number.as_str()).collect();
    let last = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == "rate_limit")
        .rfind(|e| e.who.session.as_deref().is_some_and(|s| numbers.contains(s)) || e.project == project);
    let limit = last.and_then(|e| e.data.as_ref()).map(|data| Limit {
        status: data["status"].as_str().unwrap_or_default().to_owned(),
        resets_at: data["resets_at"].as_u64(),
    });
    let found = events.iter().map(Recorded::event);
    let found = found
        .filter(|e| e.kind == HOT_SPOTS_FOUND)
        .rfind(|e| e.project == project);
    let found = found.and_then(|e| serde_json::from_value::<HotSpotsFound>(e.data.clone()?).ok());
    let hot_spots = found.into_iter().flat_map(|f| f.spots).map(|spot| HotSpot {
        path: spot.path,
        changes: spot.changes,
    });
    ProjectInfo {
        hot_spots: hot_spots.collect(),
        folders,
        repository: None,
        center_models: models.into_iter().map(str::to_owned).collect(),
        tokens: token_sums(events, project),
        limit,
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
        let state = project_state(core.events_after(0), "p", 0);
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

    #[test]
    fn the_information_tab_gives_folders_models_tokens_and_limit() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-info-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for (number, role, model, folder) in [("1", "center", "opus", "f1"), ("2", "executor", "sonnet", "f2")] {
            let data = json!({
                "number": number, "device": "d", "folder": folder, "role": role, "model": model,
                "effort": "low", "permissions": "default", "variant": "executor",
                "system": {"name": "web", "package_version": "1"}, "started_by": null,
            });
            let who = json!({"role": role, "session": number});
            put(&mut core, "p", "session_created", None, who, data)?;
        }
        let opus = json!({"role": "executor", "model": {"value": "opus"}});
        put(&mut core, "p", "tokens_used", None, opus, json!({"tokens": 5}))?;
        let who = json!({"role": "executor", "session": "2"});
        let limit = json!({"status": "rejected", "resets_at": 99});
        put(&mut core, "q", "rate_limit", None, who, limit)?;
        let info = project_info(core.events_after(0), "p", 0);
        let folder = |folder: &str| DeviceFolder {
            device: "d".into(),
            folder: folder.into(),
        };
        assert_eq!(info.folders, [folder("f1"), folder("f2")]);
        assert_eq!(info.repository, None);
        assert_eq!(info.center_models, ["opus"]);
        assert_eq!(info.tokens.len(), 2);
        let limit = Limit {
            status: "rejected".into(),
            resets_at: Some(99),
        };
        assert_eq!(info.limit, Some(limit));
        Ok(())
    }

    #[test]
    fn the_card_lists_the_latest_hot_spots_of_its_project_only() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-spots-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        for (project, path, changes) in [("p", "old.rs", 1), ("p", "new.rs", 7), ("q", "other.rs", 9)] {
            let data = json!({"spots": [{"path": path, "changes": changes}], "commit": "c"});
            let who = json!({"role": "program"});
            put(&mut core, project, HOT_SPOTS_FOUND, None, who, data)?;
        }
        let spot = HotSpot {
            path: "new.rs".into(),
            changes: 7,
        };
        assert_eq!(project_info(core.events_after(0), "p", 0).hot_spots, [spot]);
        assert!(project_info(core.events_after(0), "none", 0).hot_spots.is_empty());
        Ok(())
    }

    #[test]
    fn the_card_of_a_command_project_equals_the_card_without_from() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-from-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut data = json!({"name": "demo", "connection": "c", "device": "d", "folder": "f",
            "extra_connections": [], "extra_devices": [], "system": "web"});
        let who = json!({"role": "owner"});
        put(&mut core, "window", "project_created", None, who.clone(), data.clone())?;
        data["from"] = json!("command");
        put(&mut core, "command", "project_created", None, who, data)?;
        let window = project_info(core.events_after(0), "window", 0);
        assert_eq!(window.folders.len(), 1);
        assert_eq!(project_info(core.events_after(0), "command", 0), window);
        Ok(())
    }
}
