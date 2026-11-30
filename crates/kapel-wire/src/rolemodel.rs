//! Role model changes recorded in the journal (R-013).

use crate::base::draft;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::rolemodel::{Change, ModelRole, RoleModels};
use serde_json::{Value, json};

const KIND: &str = "role_model_changed";

const ROLES: [(ModelRole, &str); 5] = [
    (ModelRole::Center, "center"),
    (ModelRole::SubCenter, "sub_center"),
    (ModelRole::Executor, "executor"),
    (ModelRole::Reviewer, "reviewer"),
    (ModelRole::Runner, "runner"),
];

/// Appends one role model change to the journal.
pub fn record_role_model_change(core: &mut Core, change: &Change) -> Result<(), CoreError> {
    let role = ROLES
        .iter()
        .find(|(r, _)| *r == change.role)
        .map_or("", |(_, name)| name);
    let data = json!({
        "role": role,
        "was": change.was,
        "became": change.became,
        "who": change.who,
        "why": change.why,
        "at_ms": change.at_ms,
    });
    core.record(draft(KIND, Role::Program, None, data)).map(drop)
}

fn change_from(data: &Value) -> Option<Change> {
    let text = |key: &str| data.get(key)?.as_str().map(str::to_string);
    let role = data.get("role")?.as_str()?;
    Some(Change {
        role: ROLES.iter().find(|(_, name)| *name == role)?.0,
        was: text("was"),
        became: text("became")?,
        who: text("who")?,
        why: text("why")?,
        at_ms: data.get("at_ms")?.as_u64()?,
    })
}

/// The role models rebuilt from the events in order; a malformed event is skipped.
pub fn role_models_from_events(events: &[Recorded]) -> RoleModels {
    let changes: Vec<Change> = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == KIND)
        .filter_map(|e| change_from(e.data.as_ref()?))
        .collect();
    RoleModels::replay(&changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn open(name: &str) -> Result<(std::path::PathBuf, Core), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-rolemodel-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let core = Core::open(&dir.join("j.jsonl"))?;
        Ok((dir, core))
    }

    fn record_all(core: &mut Core, models: &RoleModels) -> Result<(), CoreError> {
        models
            .history()
            .iter()
            .try_for_each(|c| record_role_model_change(core, c))
    }

    #[test]
    fn executor_change_replays_to_the_same_state() -> R {
        let (dir, mut core) = open("same")?;
        let mut models = RoleModels::new();
        models.set(ModelRole::Executor, "sonnet", "owner", "start", 1)?;
        record_all(&mut core, &models)?;
        assert_eq!(role_models_from_events(core.events_after(0)), models);
        let data = core.events_after(0).last().and_then(|r| r.event().data.clone());
        assert_eq!(data.map(|d| d["role"].clone()), Some(json!("executor")));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn two_changes_keep_order_and_was_became() -> R {
        let (dir, mut core) = open("order")?;
        let mut models = RoleModels::new();
        models.set(ModelRole::SubCenter, "opus", "owner", "a", 1)?;
        models.set(ModelRole::SubCenter, "sonnet", "owner", "b", 2)?;
        record_all(&mut core, &models)?;
        let back = role_models_from_events(core.events_after(0));
        let h = back.history();
        assert_eq!((h[0].was.as_deref(), h[0].became.as_str()), (None, "opus"));
        assert_eq!((h[1].was.as_deref(), h[1].became.as_str()), (Some("opus"), "sonnet"));
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn malformed_event_is_skipped() -> R {
        let (dir, mut core) = open("bad")?;
        core.record(draft(KIND, Role::Program, None, json!({"role": "nobody"})))?;
        let mut models = RoleModels::new();
        models.set(ModelRole::Runner, "haiku", "owner", "x", 3)?;
        record_all(&mut core, &models)?;
        assert_eq!(role_models_from_events(core.events_after(0)), models);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }
}
