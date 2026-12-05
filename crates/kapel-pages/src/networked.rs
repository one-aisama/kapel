//! The owner's record that a project is networked (R-144, R-088).

use crate::backend::registered;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::Done;
use kapel_model::Role;
use kapel_wire::declaredfacts::record_networked;

/// Records, as the owner, whether a registered project serves a network or stores user data.
/// An unregistered project is refused by name and nothing is recorded.
pub fn set(core: &mut Core, project: &str, value: bool) -> Result<Done, Refusal> {
    if !registered(core.events_after(0), project) {
        return Err(Refusal::Refused(format!("no project {project}")));
    }
    record_networked(core, project, Role::Owner, value).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::declared::Fact;
    use kapel_wire::declaredfacts::project_facts;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn journal(name: &str) -> Result<Core, Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-networked-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let event =
            json!({"seq": 0, "kind": "project_registered", "project": "p", "who": {"role": "owner"}, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(core)
    }

    #[test]
    fn the_owner_records_networked_and_false_removes_it() -> R {
        let mut core = journal("set")?;
        set(&mut core, "p", true).map_err(|e| format!("{e:?}"))?;
        let last = core.events_after(0).last().map(|r| r.event().who.role);
        assert_eq!(last, Some(Role::Owner));
        assert_eq!(project_facts(core.events_after(0), "p"), [Fact::New, Fact::Networked]);
        set(&mut core, "p", false).map_err(|e| format!("{e:?}"))?;
        assert_eq!(project_facts(core.events_after(0), "p"), [Fact::New]);
        Ok(())
    }

    #[test]
    fn an_unknown_project_is_refused_by_name() -> R {
        let mut core = journal("unknown")?;
        let before = core.events_after(0).len();
        let answer = set(&mut core, "nope", true);
        assert!(
            matches!(&answer, Err(Refusal::Refused(why)) if why.contains("nope")),
            "{answer:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }
}
