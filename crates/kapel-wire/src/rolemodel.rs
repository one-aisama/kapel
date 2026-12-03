//! Role model changes recorded in the journal, also per system (R-013, R-106).

use crate::base::draft_in;
use crate::systemword::systems_from_journal;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{KAPEL_WIDE, Recorded};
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

/// The role of this name in the closed list.
pub fn role_by_name(name: &str) -> Option<ModelRole> {
    ROLES.iter().find(|(_, n)| *n == name).map(|(role, _)| *role)
}

/// The name under which the role is recorded.
pub fn role_name(role: ModelRole) -> &'static str {
    ROLES.iter().find(|(r, _)| *r == role).map_or("", |(_, name)| name)
}

/// Appends one role model change to the journal.
pub fn record_role_model_change(core: &mut Core, change: &Change) -> Result<(), CoreError> {
    append(core, change, None)
}

fn append(core: &mut Core, change: &Change, system: Option<&str>) -> Result<(), CoreError> {
    let mut data = json!({
        "role": role_name(change.role),
        "was": change.was,
        "became": change.became,
        "who": change.who,
        "why": change.why,
        "at_ms": change.at_ms,
    });
    if let Some(system) = system {
        data["system"] = json!(system);
    }
    core.record(draft_in(KAPEL_WIDE, KIND, Role::Program, None, data))
        .map(drop)
}

/// Records the model of a role as a change of the system; a refusal records nothing (R-013, R-106).
pub fn set_system_role_model(
    core: &mut Core,
    system: &str,
    role: ModelRole,
    model: &str,
    who: &str,
    why: &str,
    at_ms: u64,
) -> Result<(), String> {
    let events = core.events_after(0);
    let store = systems_from_journal(events).map_err(|e| format!("the system history is broken: {e:?}"))?;
    let entry = store.get(system).ok_or_else(|| format!("unknown system: {system}"))?;
    if entry.is_archived() {
        return Err(format!("the system is archived: {system}"));
    }
    if why.trim().is_empty() {
        return Err("the reason is empty".into());
    }
    let mut models = system_role_models(events, system);
    let was = models.get(role).map(str::to_string);
    if was.as_deref() == Some(model) {
        return Err(format!("the model is unchanged: {model}"));
    }
    models.set(role, model, who, why, at_ms).map_err(|e| e.to_string())?;
    let change = Change {
        role,
        was,
        became: model.to_string(),
        who: who.to_string(),
        why: why.to_string(),
        at_ms,
    };
    append(core, &change, Some(system)).map_err(|e| format!("{e:?}"))
}

fn change_from(data: &Value) -> Option<Change> {
    let text = |key: &str| data.get(key)?.as_str().map(str::to_string);
    let role = data.get("role")?.as_str()?;
    Some(Change {
        role: role_by_name(role)?,
        was: text("was"),
        became: text("became")?,
        who: text("who")?,
        why: text("why")?,
        at_ms: data.get("at_ms")?.as_u64()?,
    })
}

/// The role models outside any system, rebuilt from the events in order; a malformed event is skipped.
pub fn role_models_from_events(events: &[Recorded]) -> RoleModels {
    fold(events, None)
}

/// The role models of one system, rebuilt from its events only (R-106).
pub fn system_role_models(events: &[Recorded], system: &str) -> RoleModels {
    fold(events, Some(&Value::from(system)))
}

fn fold(events: &[Recorded], system: Option<&Value>) -> RoleModels {
    let changes: Vec<Change> = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.kind == KIND)
        .filter_map(|e| e.data.as_ref())
        .filter(|data| data.get("system") == system)
        .filter_map(change_from)
        .collect();
    RoleModels::replay(&changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::systemlife::archive_system;
    use crate::systemword::{Asked, create_system};
    use crate::testdir::TestDir;
    use kapel_env::change::Actor;
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_system::record::Author;
    use kapel_system::system::System;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn open(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("rolemodel", name)?;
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
        let (_dir, mut core) = open("same")?;
        let mut models = RoleModels::new();
        models.set(ModelRole::Executor, "sonnet", "owner", "start", 1)?;
        record_all(&mut core, &models)?;
        assert_eq!(role_models_from_events(core.events_after(0)), models);
        let data = core.events_after(0).last().and_then(|r| r.event().data.clone());
        assert_eq!(data.map(|d| d["role"].clone()), Some(json!("executor")));
        let project = core.events_after(0).last().map(|r| r.event().project.as_str());
        assert_eq!(project, Some(KAPEL_WIDE));
        Ok(())
    }

    #[test]
    fn two_changes_keep_order_and_was_became() -> R {
        let (_dir, mut core) = open("order")?;
        let mut models = RoleModels::new();
        models.set(ModelRole::SubCenter, "opus", "owner", "a", 1)?;
        models.set(ModelRole::SubCenter, "sonnet", "owner", "b", 2)?;
        record_all(&mut core, &models)?;
        let back = role_models_from_events(core.events_after(0));
        let h = back.history();
        assert_eq!((h[0].was.as_deref(), h[0].became.as_str()), (None, "opus"));
        assert_eq!((h[1].was.as_deref(), h[1].became.as_str()), (Some("opus"), "sonnet"));
        Ok(())
    }

    #[test]
    fn malformed_event_is_skipped() -> R {
        let (_dir, mut core) = open("bad")?;
        core.record(draft_in("kapel", KIND, Role::Program, None, json!({"role": "nobody"})))?;
        let mut models = RoleModels::new();
        models.set(ModelRole::Runner, "haiku", "owner", "x", 3)?;
        record_all(&mut core, &models)?;
        assert_eq!(role_models_from_events(core.events_after(0)), models);
        Ok(())
    }

    fn create(core: &mut Core, name: &str) -> Result<Author, Box<dyn std::error::Error>> {
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "kapel",
            actor: &Actor::Center,
            author: &author,
        };
        let system = System {
            name: name.into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![],
                docs: vec![],
            },
        };
        create_system(core, asked, system).map_err(|e| format!("{e:?}"))?;
        Ok(author)
    }

    #[test]
    fn two_systems_keep_separate_models_and_histories() -> R {
        let (_dir, mut core) = open("systems")?;
        create(&mut core, "web")?;
        create(&mut core, "cli")?;
        let role = ModelRole::Executor;
        set_system_role_model(&mut core, "web", role, "sonnet", "owner", "a", 1)?;
        set_system_role_model(&mut core, "cli", role, "haiku", "owner", "b", 2)?;
        set_system_role_model(&mut core, "web", role, "opus", "owner", "c", 3)?;
        let web = system_role_models(core.events_after(0), "web");
        let cli = system_role_models(core.events_after(0), "cli");
        assert_eq!((web.get(role), cli.get(role)), (Some("opus"), Some("haiku")));
        assert_eq!((web.history().len(), cli.history().len()), (2, 1));
        assert_eq!(web.history()[1].was.as_deref(), Some("sonnet"));
        assert_eq!(cli.history()[0].was, None);
        assert_eq!(role_models_from_events(core.events_after(0)), RoleModels::new());
        Ok(())
    }

    #[test]
    fn refusals_record_nothing() -> R {
        let (_dir, mut core) = open("refused")?;
        create(&mut core, "web")?;
        let author = create(&mut core, "old")?;
        archive_system(&mut core, "kapel", "old", &author).map_err(|e| format!("{e:?}"))?;
        let role = ModelRole::Center;
        set_system_role_model(&mut core, "web", role, "opus", "owner", "start", 1)?;
        let before = core.events_after(0).len();
        for (system, model, why, expected) in [
            ("none", "sonnet", "x", "unknown system"),
            ("old", "sonnet", "x", "archived"),
            ("web", " ", "x", "model name is empty"),
            ("web", "sonnet", " ", "reason is empty"),
            ("web", "opus", "x", "unchanged"),
        ] {
            let got = set_system_role_model(&mut core, system, role, model, "owner", why, 2);
            assert!(matches!(&got, Err(e) if e.contains(expected)), "{got:?}");
            assert_eq!(core.events_after(0).len(), before);
        }
        Ok(())
    }
}
