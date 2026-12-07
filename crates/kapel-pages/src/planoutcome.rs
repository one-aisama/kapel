//! The owner's postponing or override of the plan item of a unit by the owner's word (R-045, R-021, R-020).

use crate::backend::registered;
use kapel_core::core::{Core, CoreError};
use kapel_core::pages::Refusal;
use kapel_link::Done;
use kapel_model::Role;
use kapel_plan::{ItemOutcome, PlanFile};
use kapel_wire::itemoutcome::{ItemOutcomeError, OutcomeAsk, record};
use kapel_wire::word::record_word;
use kapel_word::{Origin, PlanChange, Subject, Verdict, WordKind, WordRecorder};

fn refused(why: impl Into<String>) -> Refusal {
    Refusal::Refused(why.into())
}

/// Why the batch failed: the outcome was refused or the journal did not take it.
enum Failed {
    Outcome(ItemOutcomeError),
    Core(CoreError),
}

impl From<CoreError> for Failed {
    fn from(e: CoreError) -> Self {
        Self::Core(e)
    }
}

/// Records the owner's word and the outcome `defer` or `override` of the item of the unit, all or nothing.
#[allow(
    clippy::too_many_arguments,
    reason = "the action carries these fields from the owner panel"
)]
pub fn give(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    unit: &str,
    outcome: &str,
    reason: &str,
    title: Option<&str>,
    now_ms: u64,
) -> Result<Done, Refusal> {
    let (outcome, change) = match outcome {
        "defer" => (ItemOutcome::Defer, PlanChange::Defer),
        "override" => (ItemOutcome::Override, PlanChange::Override),
        _ => return Err(refused("the outcome is defer or override")),
    };
    if reason.trim().is_empty() {
        return Err(refused("a reason is needed"));
    }
    if !registered(core.events_after(0), project) {
        return Err(refused(format!("no project {project}")));
    }
    let planned = plan.units.iter().find(|u| u.id == unit);
    let item = &planned
        .ok_or_else(|| refused(format!("no unit {unit} in the plan")))?
        .item;
    let subject = Subject {
        project: project.into(),
        target: item.clone(),
    };
    let origin = Origin::OwnerPanel { panel: "tui".into() };
    let recorder = WordRecorder::new().record(
        origin,
        WordKind::PlanItem,
        reason.into(),
        subject,
        now_ms,
        Some(Verdict::Yes),
        None,
        Some(change),
    );
    let word = recorder.map_err(|e| refused(e.to_string()))?;
    let ask = OutcomeAsk {
        item,
        outcome,
        reason,
        new_title: title,
    };
    core.batch(|core| {
        record_word(core, &word)?;
        record(core, project, plan, &ask, Role::Owner, "tui").map_err(Failed::Outcome)
    })
    .map_err(|e| match e {
        Failed::Outcome(ItemOutcomeError::Core(e)) | Failed::Core(e) => Refusal::Unavailable(e.to_string()),
        Failed::Outcome(e) => refused(e.to_string()),
    })?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::Recorded;
    use kapel_plan::parse_plan;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn setup(name: &str) -> Result<(TestDir, Core, PlanFile), Box<dyn std::error::Error>> {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-planoutcome-{name}-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let registration = json!({"seq": 0, "kind": "project_registered", "project": "p", "unit": null,
            "who": {"role": "program", "session": null}, "data": data});
        core.record(serde_json::from_value(registration)?)?;
        let text =
            "wave=1\n[[item]]\nid='V'\ntitle='seen'\nwave=1\nview=true\n[[item]]\nid='T'\ntitle='tech'\nwave=1\n";
        let unit = |id, item| format!("[[unit]]\nid='{id}'\nitem='{item}'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
        let plan = parse_plan(&format!("{text}{}{}", unit("U-1", "V"), unit("U-2", "T")));
        Ok((TestDir(dir.0.clone()), core, plan.map_err(|e| format!("{e:?}"))?))
    }

    fn last(core: &Core, kind: &str) -> Option<serde_json::Value> {
        let mut events = core.events_after(0).iter().map(Recorded::event);
        events.rfind(|e| e.kind == kind)?.data.clone()
    }

    #[test]
    fn items_are_postponed_or_overridden_by_the_word_and_refusals_record_nothing() -> R {
        let (_dir, mut core, plan) = setup("all")?;
        let before = core.events_after(0).len();
        let cases = [
            ("q", "U-1", "defer", "why", None),
            ("p", "U-9", "defer", "why", None),
            ("p", "U-1", "continue", "why", None),
            ("p", "U-1", "defer", " ", None),
            ("p", "U-1", "override", "why", None),
            ("p", "U-1", "override", "why", Some(" ")),
        ];
        for (project, unit, outcome, reason, title) in cases {
            let answer = give(&mut core, &plan, project, unit, outcome, reason, title, 1);
            assert!(matches!(answer, Err(Refusal::Refused(_))), "{answer:?}");
            assert_eq!(core.events_after(0).len(), before);
        }
        let untitled = give(&mut core, &plan, "p", "U-1", "override", "why", None, 1);
        assert!(matches!(&untitled, Err(Refusal::Refused(why)) if why == "an override needs a new title"));
        let done = give(&mut core, &plan, "p", "U-1", "defer", "later", None, 2).map_err(|e| format!("{e:?}"))?;
        let data = last(&core, "item_outcome").ok_or("no outcome")?;
        assert_eq!(
            (&data["item"], &data["outcome"], &data["reason"]),
            (&json!("V"), &json!("defer"), &json!("later"))
        );
        assert_eq!(core.events_after(0).last().map(|r| r.event().seq), done.seq);
        assert_eq!(last(&core, "owner_word").ok_or("no word")?["subject"]["target"], "V");
        give(&mut core, &plan, "p", "U-1", "override", "reword", Some("new"), 3).map_err(|e| format!("{e:?}"))?;
        let data = last(&core, "item_outcome").ok_or("no outcome")?;
        assert_eq!((&data["title"], &data["old_title"]), (&json!("new"), &json!("seen")));
        give(&mut core, &plan, "p", "U-2", "defer", "technical", None, 4).map_err(|e| format!("{e:?}"))?;
        assert_eq!(last(&core, "item_outcome").ok_or("no outcome")?["item"], "T");
        Ok(())
    }
}
