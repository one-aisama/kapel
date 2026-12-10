//! The queue of sub-center scopes: which plan item the next sub-center gets (R-016).

use crate::buildloop::SubcenterAsk;
use crate::pick::statuses;
use crate::subcenterreport::reported;
use crate::subcenterstart::{live_scopes, live_scopes_in};
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_metrics::settings::Settings;
use kapel_model::UnitStatus;
use kapel_plan::{PlanFile, UsageDecision, UsageReading, decide};

/// The numbers of the project's sub-centers whose sessions have not ended.
pub fn live_subcenters(core: &Core, project: &str) -> Vec<String> {
    live_subcenters_in(core, core.events_after(0), project)
}

/// The same for events given one by one, such as the project's events from the index.
pub fn live_subcenters_in<'a>(
    core: &Core,
    events: impl IntoIterator<Item = &'a Recorded>,
    project: &str,
) -> Vec<String> {
    let scopes = live_scopes_in(core, events, project);
    scopes.into_iter().map(|scope| scope.owner).collect()
}

/// The next scope to deploy: the first item of the current wave, in plan order, that has an unfinished unit and no live
/// sub-center without a report; `None` also at `max_subcenters` live ones or at the usage threshold (R-016, R-039).
pub fn next_scope(
    core: &Core,
    project: &str,
    plan: &PlanFile,
    settings: &Settings,
    reading: UsageReading,
) -> Option<SubcenterAsk> {
    let number = |name: &str| settings.get(name).and_then(|value| u32::try_from(value).ok());
    let mut live = live_scopes(core, project);
    // A sub-center with a report has ended: it holds neither a place nor its items.
    let reported = reported(core.events_after(0), project);
    live.retain(|scope| !reported.contains(&scope.owner.as_str()));
    let full = live.len() >= number("max_subcenters")? as usize;
    if full || decide(reading, number("usage_stop_percent")?) == UsageDecision::Stop {
        return None;
    }
    let known = statuses(core, project);
    let open = |id: &String| {
        !matches!(
            known.get(id),
            Some(UnitStatus::Done | UnitStatus::Merged | UnitStatus::Dropped)
        )
    };
    let item = plan.items.iter().find(|item| {
        item.wave == plan.wave
            && plan.units.iter().any(|unit| unit.item == item.id && open(&unit.id))
            && !live.iter().any(|scope| scope.items.contains(&item.id))
    })?;
    Some(SubcenterAsk {
        items: vec![item.id.clone()],
        areas: Vec::new(),
        worktree_roots: Vec::new(),
        line_cap: number("subcenter_line_cap")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::pick::enlist;
    use crate::session::{record_created, record_incoming};
    use crate::status::record_move_in;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_sessions::{Effort, Permissions, RoleVariant, SessionRecord, SystemRef};
    use serde_json::json;

    fn session(number: &str) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role: Role::Center,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: Some("S-0".into()),
            connection: None,
        }
    }

    #[test]
    fn of_three_items_two_are_deployed_and_an_ended_session_frees_the_third() -> Result<(), Box<dyn std::error::Error>>
    {
        let dir = TestDir::new("scopequeue", "three")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let mut text = String::from("wave = 1\n");
        for n in 1..=3 {
            text += &format!("[[item]]\nid = \"P-{n}\"\ntitle = \"t\"\nwave = 1\n");
            text += &format!("[[unit]]\nid = \"U-{n}\"\nitem = \"P-{n}\"\n");
            text += "title = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\n";
        }
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        enlist(&mut core, "p", &plan).map_err(|e| format!("{e:?}"))?;
        let settings = Settings::default();
        let low = UsageReading { percent: 10 };
        let next = |core: &Core, reading| next_scope(core, "p", &plan, &settings, reading).map(|ask| ask.items);
        for (number, item) in [("S-1", "P-1"), ("S-2", "P-2")] {
            let ask = next_scope(&core, "p", &plan, &settings, low).ok_or("no scope")?;
            let expected = SubcenterAsk {
                items: vec![item.into()],
                areas: Vec::new(),
                worktree_roots: Vec::new(),
                line_cap: 15,
            };
            assert_eq!(ask, expected);
            record_created(&mut core, &session(number), "p")?;
            let data = json!({"owner": number, "items": ask.items, "areas": ask.areas});
            core.record(draft_in("p", "subcenter_scope", Role::Program, None, data))?;
        }
        assert_eq!(next(&core, low), None);
        assert_eq!(live_subcenters(&core, "p"), ["S-1", "S-2"]);

        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        record_move_in(&mut core, "p", "U-1", UnitStatus::Dropped, Role::Center, &proof)
            .map_err(|e| format!("{e:?}"))?;
        for line in [
            r#"{"type": "system", "subtype": "init", "model": "m1"}"#,
            r#"{"type": "result", "subtype": "success", "is_error": false}"#,
        ] {
            let incoming = kapel_claude::parse_line(line).map_err(|e| format!("{e:?}"))?;
            record_incoming(&mut core, &session("S-1"), "p", &incoming)?;
        }
        assert_eq!(live_subcenters(&core, "p"), ["S-2"]);
        assert_eq!(next(&core, low), Some(vec!["P-3".into()]));
        assert_eq!(next(&core, UsageReading { percent: 99 }), None);
        Ok(())
    }
}
