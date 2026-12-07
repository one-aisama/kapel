//! Refuses findings of added reviewer questions that name no rule or requirement (R-147).

use kapel_core::core::Core;
use kapel_env::class::ElementKind;
use kapel_gate::addedfinding::check_added_findings;
use kapel_journal::Recorded;
use kapel_project::projectsystem::current_system;
use kapel_wire::systemword::systems_from_journal;

use crate::reviews::{ReviewCtx, program_event, record};

/// Why a fail verdict whose findings were all refused goes to the center.
pub(crate) const ONLY_UNNAMED: &str = "the reviewer's only findings name no rule or requirement";

/// The ids of the rules of the project's system that are not questions.
fn rule_ids(project: &str, events: &[Recorded]) -> Result<Vec<String>, String> {
    let Some(name) = current_system(project, events) else {
        return Ok(Vec::new());
    };
    let store = systems_from_journal(events).map_err(|error| format!("{error:?}"))?;
    let elements = store.get(&name).map(|entry| &entry.system().package.elements);
    let rules = elements.into_iter().flatten();
    let rules = rules.filter(|e| e.kind == ElementKind::Rule && !e.id.starts_with("question-"));
    Ok(rules.map(|e| e.id.clone()).collect())
}

/// The words of `text` of the form `R-<digits>`.
fn requirement_ids(text: &str) -> impl Iterator<Item = String> {
    let words = text.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'));
    let is_id = |word: &&str| {
        let number = word.strip_prefix("R-");
        number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    words.filter(is_id).map(str::to_owned)
}

/// `reasons` without the refused findings, which are journaled in one event `finding_refused`.
/// When the system cannot be read, nothing is refused.
pub(crate) fn filtered(core: &mut Core, ctx: &ReviewCtx, unit: &str, commit: &str, reasons: String) -> String {
    let mut known = match rule_ids(ctx.project, core.events_after(0)) {
        Ok(ids) => ids,
        Err(error) => {
            eprintln!("kapel: the findings of unit {unit} are not checked: {error}");
            return reasons;
        }
    };
    known.extend(requirement_ids(&reasons));
    let Err(refused) = check_added_findings(&reasons, &known) else {
        return reasons;
    };
    let kept: Vec<&str> = reasons
        .lines()
        .filter(|line| !refused.iter().any(|r| r == line))
        .collect();
    let data = serde_json::json!({"lines": refused});
    let mut event = program_event(ctx, "finding_refused", unit, data);
    event.commit = Some(commit.to_owned());
    record(core, event);
    kept.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::path::Path;

    use kapel_device::card::Os;
    use kapel_wire::buildloop::Signal;
    use serde_json::json;

    use super::*;
    use crate::reviewanswers;
    use crate::reviews::Reviews;
    use crate::testdir::TestDir;

    type R = Result<(), Box<dyn Error>>;

    /// The signal of the answer, the reasons stored for it and the data of each `finding_refused`.
    type Seen = (Option<Signal>, Option<String>, Vec<serde_json::Value>);

    fn answered(label: &str, text: &str) -> Result<Seen, Box<dyn Error>> {
        let dir = TestDir::new("kapel-addedrefusal", label)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let ctx = ReviewCtx {
            repo: Path::new("repo"),
            project: "p",
            env_version: "env-1",
            system: Os::Linux,
        };
        let mut reviews = Reviews::default();
        reviews.handed_in("U-1", "c1", "b0");
        let signal = reviews.answer(&mut core, &ctx, "U-1", "2", Some(text));
        let events = core.events_after(0);
        let stored = reviewanswers::read(events, "p", "U-1", "c1").0;
        let refused = events.iter().map(Recorded::event);
        let refused = refused.filter(|e| e.kind == "finding_refused");
        let refused = refused.filter_map(|e| e.data.clone()).collect();
        Ok((signal, stored.map(|answer| answer.reasons), refused))
    }

    #[test]
    fn an_unnamed_finding_is_removed_and_journaled() -> R {
        let seen = answered("unnamed", "VERDICT: pass\nfine\nQ question-tests: looks weak")?;
        let data = json!({"lines": ["Q question-tests: looks weak"]});
        assert_eq!(seen, (None, Some("fine".to_owned()), vec![data]));
        Ok(())
    }

    #[test]
    fn a_finding_naming_a_requirement_stays() -> R {
        let seen = answered("named", "VERDICT: fail\nQ question-tests: breaks (R-147).")?;
        let kept = "Q question-tests: breaks (R-147).".to_owned();
        assert_eq!(seen, (None, Some(kept), Vec::new()));
        Ok(())
    }

    #[test]
    fn a_fail_with_only_unnamed_findings_goes_to_the_center() -> R {
        let seen = answered("center", "VERDICT: fail\nQ question-tests: see R-x")?;
        assert_eq!(seen.0, Some(Signal::NoHandIn { unit: "U-1".into() }));
        assert_eq!((seen.1, seen.2.len()), (None, 1));
        Ok(())
    }
}
