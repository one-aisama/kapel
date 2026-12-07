//! The counters of a project's system are counted over its journal; a reached threshold is recorded (R-090).

use crate::base::draft_in;
use crate::systemword::systems_from_journal;
use kapel_core::core::Core;
use kapel_env::counter::Reached;
use kapel_env::countersignal::{ActionRunner, on_reached};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_project::projectsystem::current_system;
use kapel_system::counterbody::{CounterBody, parse};
use serde_json::json;
use std::convert::Infallible;

const REACHED: &str = "counter_reached";
const DAY_MS: u64 = 86_400_000;

/// The program performs no action of a system counter: the action stays due for the center.
struct Due;

impl ActionRunner for Due {
    type Error = Infallible;

    fn run(&mut self, _reached: &Reached) -> Result<(), Infallible> {
        Ok(())
    }
}

/// The events that count: of the declared kind, matching the filter, inside the window and after the last signal.
fn matches(events: &[Recorded], project: &str, id: &str, body: &CounterBody, now_ms: u64) -> usize {
    let mine = || events.iter().filter(|r| r.event().project == project);
    let signals = mine().map(Recorded::event).filter(|e| e.kind == REACHED);
    let last = signals
        .filter(|e| e.data.as_ref().is_some_and(|d| d["counter"] == id))
        .map(|e| e.seq)
        .max();
    let from = match body.window_days {
        0 => 0,
        days => now_ms.saturating_sub(u64::from(days) * DAY_MS),
    };
    mine()
        .filter(|r| r.at_ms() >= from && Some(r.event().seq) > last && r.event().kind == body.event)
        .filter(|r| {
            let data = r.event().data.as_ref();
            let has = |(key, value): (&String, &String)| data.is_some_and(|d| d[key] == value.as_str());
            body.filter.iter().all(has)
        })
        .count()
}

/// Records `counter_reached` for each counter of the project's current system that is at its threshold.
/// A counter whose body does not parse is skipped; nothing goes to the owner's inbox.
pub fn count_system_counters(core: &mut Core, project: &str, now_ms: u64) -> Result<(), String> {
    let Some(name) = current_system(project, core.events_after(0)) else {
        return Ok(());
    };
    let store = systems_from_journal(core.events_after(0)).map_err(|e| format!("{e:?}"))?;
    let entry = store.get(&name).ok_or_else(|| format!("there is no system {name}"))?;
    for part in &entry.system().counters {
        let id = format!("system:{}", part.id);
        let Ok(body) = parse(&part.id, &part.body) else {
            continue;
        };
        let found = matches(core.events_after(0), project, &id, &body, now_ms);
        let count = u32::try_from(found).unwrap_or(u32::MAX);
        if count < body.counter.threshold() {
            continue;
        }
        let reached = Reached {
            counter: id,
            threshold: body.counter.threshold(),
            count,
            action: body.counter.action().to_string(),
        };
        let mut data = on_reached(&reached, None, &mut Due).center.data;
        data["result"] = json!("due");
        let event = draft_in(project, REACHED, Role::Program, None, data);
        core.record(event).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projectlife::switch_project_system;
    use crate::systemauthored::apply_authored;
    use crate::testdir::TestDir;
    use kapel_env::package::Package;
    use kapel_journal::Who;
    use kapel_project::card::{ProjectKind, register};
    use kapel_project::registry::registration_event;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A project "p" on a system with one counter: 2 red gates within a day.
    fn setup(name: &str) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("systemcounters", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = |role| Who {
            role,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let body = "threshold = 2\naction = 'cut'\nevent = 'gate'\nwindow_days = 1\n[filter]\nresult = 'red'";
        let file = json!({
            "name": "web", "logic": "build in steps", "plan_template": "template",
            "steps": [], "rules": [], "utilities": [], "hooks": [], "watchers": [],
            "counters": [{"id": "reds", "description": "red gates", "location": "counters/reds", "body": body}],
            "package": {"version": 1, "docs": [], "elements": [{"id": "guard", "kind": "guard",
                "class": "quality", "topic": "other", "enabled": true, "text": "run"}]},
        });
        apply_authored(&mut core, "system-1", None, &file.to_string())?;
        let package: Package = serde_json::from_value(file["package"].clone())?;
        let reg = register(1, "p", ProjectKind::New, &package).map_err(|e| format!("{e:?}"))?;
        core.record(registration_event(&reg, who(Role::Owner))?)?;
        switch_project_system(&mut core, "p", who(Role::Owner), "web")?;
        Ok((dir, core))
    }

    fn gate(core: &mut Core, result: &str) -> Result<u64, Box<dyn std::error::Error>> {
        let event = draft_in("p", "gate", Role::Program, None, json!({"result": result}));
        Ok(core.record(event)?.at_ms())
    }

    fn signals(core: &Core) -> Vec<serde_json::Value> {
        let all = core.events_after(0).iter().map(Recorded::event);
        all.filter(|e| e.kind == REACHED)
            .filter_map(|e| e.data.clone())
            .collect()
    }

    #[test]
    fn the_threshold_records_once_and_other_data_is_not_counted() -> R {
        let (_dir, mut core) = setup("once")?;
        gate(&mut core, "red")?;
        let now = gate(&mut core, "green")?;
        count_system_counters(&mut core, "p", now)?;
        assert!(signals(&core).is_empty());
        let now = gate(&mut core, "red")?;
        count_system_counters(&mut core, "p", now)?;
        count_system_counters(&mut core, "p", now)?;
        let want = json!({"counter": "system:reds", "threshold": 2, "count": 2,
            "action": "cut", "to": "center", "result": "due"});
        assert_eq!(signals(&core), [want]);
        assert!(core.events_after(0).iter().all(|r| !r.event().kind.contains("inbox")));
        Ok(())
    }

    #[test]
    fn events_older_than_the_window_are_not_counted() -> R {
        let (_dir, mut core) = setup("window")?;
        let old = gate(&mut core, "red")?;
        std::thread::sleep(std::time::Duration::from_millis(5));
        gate(&mut core, "red")?;
        count_system_counters(&mut core, "p", old + DAY_MS + 1)?;
        assert!(signals(&core).is_empty());
        count_system_counters(&mut core, "p", old + DAY_MS)?;
        assert_eq!(signals(&core).len(), 1);
        Ok(())
    }
}
