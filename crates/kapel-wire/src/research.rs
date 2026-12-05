//! Researches the center asks for: asked, started and reported (R-016).

use crate::base::draft_in;
use crate::centerapply::ApplyError;
use crate::centerplan::with_cuts;
use kapel_core::core::{Core, CoreError};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde::{Deserialize, Serialize};
use serde_json::json;

const ASKED: &str = "research_asked";
const STARTED: &str = "research_started";

/// A question for a research sub-session and the plan item or requirement it relies on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Research {
    pub question: String,
    pub relies_on: String,
}

/// Whether the session `number` is a research session: numbered `research-<n>`.
pub fn is_research(number: &str) -> bool {
    number.starts_with("research-")
}

/// Whether `id` has the form R-NNN.
pub(crate) fn is_requirement_id(id: &str) -> bool {
    let number = id.strip_prefix("R-").unwrap_or("");
    number.len() == 3 && number.bytes().all(|b| b.is_ascii_digit())
}

/// Records each research not yet asked in the project, authored by the center; refuses them all
/// when one relies on neither a plan item nor a requirement id.
pub fn record_asked(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    researches: &[Research],
) -> Result<(), ApplyError> {
    let items = with_cuts(plan, core.events_after(0), project).items;
    let known = |id: &str| is_requirement_id(id) || items.iter().any(|i| i.id == id);
    if let Some(bad) = researches.iter().find(|r| !known(&r.relies_on)) {
        let reason = format!(
            "relies_on of a RESEARCH line is no plan item or requirement: `{}`",
            bad.relies_on
        );
        return Err(ApplyError::Refused(reason));
    }
    core.batch(|core| {
        for research in researches {
            let data = json!(research);
            let mut events = core.events_after(0).iter().map(Recorded::event);
            if events.any(|e| e.kind == ASKED && e.project == project && e.data.as_ref() == Some(&data)) {
                continue;
            }
            let mut event = draft_in(project, ASKED, Role::Center, None, data);
            event.who.session = Some(session.to_string());
            core.record(event)?;
        }
        Ok(())
    })
}

/// The asked researches of the project that are not started, each with the seq of its ask.
pub fn pending(events: &[Recorded], project: &str) -> Vec<(u64, Research)> {
    let own = || events.iter().map(Recorded::event).filter(|e| e.project == project);
    let started: Vec<u64> = own().filter(|e| e.kind == STARTED).filter_map(|e| e.cause).collect();
    own()
        .filter(|e| e.kind == ASKED && !started.contains(&e.seq))
        .filter_map(|e| Some((e.seq, Research::deserialize(e.data.as_ref()?).ok()?)))
        .collect()
}

/// Records that `session` started the research asked at seq `asked`.
pub fn record_started(
    core: &mut Core,
    project: &str,
    session: &str,
    asked: u64,
    relies_on: &str,
) -> Result<(), CoreError> {
    let data = json!({"session": session, "relies_on": relies_on});
    let mut event = draft_in(project, STARTED, Role::Program, None, data);
    event.cause = Some(asked);
    core.record(event)?;
    Ok(())
}

/// Records the report of the research that `session` did.
pub fn record_report(
    core: &mut Core,
    project: &str,
    session: &str,
    relies_on: &str,
    text: &str,
) -> Result<(), CoreError> {
    let data = json!({"session": session, "relies_on": relies_on, "text": text});
    core.record(draft_in(project, "research_report", Role::Program, None, data))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn on(relies_on: &str) -> Research {
        Research {
            question: "q".to_string(),
            relies_on: relies_on.to_string(),
        }
    }

    #[test]
    fn an_asked_research_is_pending_until_started_and_its_report_is_recorded() -> R {
        let dir = TestDir::new("research", "life")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let plan = parse_plan("wave=1\nitem=[{id='P',title='t',wave=1}]\n").map_err(|e| format!("{e:?}"))?;
        let before = core.events_after(0).len();
        let refused = record_asked(&mut core, "web", "s-1", &plan, &[on("P"), on("P-9")]);
        assert!(matches!(refused, Err(ApplyError::Refused(r)) if r.contains("P-9")));
        assert_eq!(core.events_after(0).len(), before);
        for _ in 0..2 {
            record_asked(&mut core, "web", "s-1", &plan, &[on("P"), on("R-016")]).map_err(|e| format!("{e:?}"))?;
        }
        let asked = core.events_after(0)[before].event();
        assert_eq!(
            (asked.who.role, asked.who.session.as_deref()),
            (Role::Center, Some("s-1"))
        );
        let open = pending(core.events_after(0), "web");
        assert_eq!(open.iter().map(|o| &o.1).collect::<Vec<_>>(), [&on("P"), &on("R-016")]);
        assert_eq!(pending(core.events_after(0), "other"), []);
        record_started(&mut core, "web", "s-2", open[0].0, "P")?;
        assert_eq!(pending(core.events_after(0), "web"), open[1..]);
        record_report(&mut core, "web", "s-2", "P", "found")?;
        let new: Vec<_> = core
            .events_after(0)
            .iter()
            .skip(before + 2)
            .map(Recorded::event)
            .collect();
        assert_eq!(
            (new[0].kind.as_str(), new[1].kind.as_str()),
            (STARTED, "research_report")
        );
        assert_eq!(new[0].data, Some(json!({"session": "s-2", "relies_on": "P"})));
        assert_eq!(
            new[1].data,
            Some(json!({"session": "s-2", "relies_on": "P", "text": "found"}))
        );
        Ok(())
    }
}
