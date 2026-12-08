//! The Structure step run again after a new baseline: its event and the notice for the creation session (R-028, R-046).

use crate::basereviewrounds::structure_failed_rounds;
use crate::projectfiles::load_project_or;
use crate::structurestale::{Stale, stale};
use crate::wire_basereview::{review_journaled, structure_ask};
use crate::wire_steps::{REVIEW_FAILED, StepEnv, evidence_file, structure_target};
use kapel_journal::{Event, Recorded, Who};
use kapel_project::steplog::step_event;
use kapel_project::structure::Structure;
use kapel_project::template::Step;
use kapel_sessions::NewEvent;
use kapel_wire::planrebuild::from_journal;
use kapel_wire::word::words_from_events;
use kapel_word::Verdict;
use sha2::{Digest, Sha256};
use std::path::Path;

/// The kind of the event that says the structure follows a baseline.
pub const KIND: &str = "structure_updated";

/// The event when the structure is stale and its file holds both diagrams tied to the current baseline.
pub fn rerun(project_dir: &Path, events: &[Recorded], who: Who) -> Result<Option<Event>, String> {
    let files = load_project_or(project_dir, |name| from_journal(events, name))?;
    let project = files.file.name.as_str();
    let Some(stale) = stale(project, events) else {
        return Ok(None);
    };
    let structure = evidence_file(&files.repo, "structure.toml", toml::from_str::<Structure>)?;
    if !structure.missing().is_empty() || !structure.tied_to(stale.baseline) {
        return Ok(None);
    }
    let data = serde_json::json!({ "baseline": stale.baseline, "requirements": stale.requirements });
    Ok(Some(Event {
        kind: KIND.to_string(),
        data: Some(data),
        ..step_event(project, Step::Structure, who)
    }))
}

/// Like `rerun`, but the event comes only after a fresh review of the structure file or the owner's yes on its hash;
/// the events of the review session are pushed onto `journal`, and a refusal carries the reasons.
pub fn rerun_reviewed(
    project_dir: &Path,
    events: &[Recorded],
    who: Who,
    env: &StepEnv,
    journal: &mut Vec<NewEvent>,
) -> Result<Option<Event>, String> {
    let Some(mut event) = rerun(project_dir, events, who)? else {
        return Ok(None);
    };
    let files = load_project_or(project_dir, |name| from_journal(events, name))?;
    let project = files.file.name.as_str();
    let text = std::fs::read_to_string(files.repo.join(".kapel/template/structure.toml")).map_err(|e| e.to_string())?;
    let target = structure_target(&format!("{:x}", Sha256::digest(&text)));
    let accepted = words_from_events(events)
        .iter()
        .any(|w| w.subject.project == project && w.subject.target == target && w.verdict == Some(Verdict::Yes));
    let (passed, review) = if accepted {
        let failed = structure_failed_rounds(events, project);
        (true, format!("accepted by the owner after {failed} failed rounds"))
    } else {
        let role = &files.file.roles.reviewer;
        let session = crate::sessionnumbers::next_name("review", events);
        let model = (role.model.as_str(), role.effort);
        let ask = structure_ask(&files.requirements, &text);
        review_journaled(
            &env.claude,
            &files.repo,
            &session,
            project,
            model,
            events,
            &ask,
            env.review_timeout,
            journal,
        )?
    };
    if !passed {
        return Err(format!("{REVIEW_FAILED}structure update refused: {review}"));
    }
    if let Some(data) = event.data.as_mut().and_then(serde_json::Value::as_object_mut) {
        data.insert("review".into(), review.into());
    }
    Ok(Some(event))
}

/// Tells the creation session what to redo: the changed requirements and the baseline to tie the diagrams to.
pub fn notice(stale: &Stale) -> String {
    let ids: Vec<String> = stale.requirements.iter().map(|id| format!("R-{id:03}")).collect();
    let changed = if ids.is_empty() {
        "none named".to_string()
    } else {
        ids.join(", ")
    };
    let baseline = stale.baseline;
    format!(
        "The requirements changed in baseline {baseline} (changed: {changed}). \
         Update the structure diagrams and tie both to baseline {baseline} in .kapel/template/structure.toml."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structurestale::tests::{baseline, setup};
    use crate::viewpending::view_why;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn who() -> Who {
        Who {
            role: kapel_model::Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    fn write(dir: &Path, structure_baseline: u32) -> R {
        write_text(dir, structure_baseline, "d")
    }

    fn write_text(dir: &Path, structure_baseline: u32, text: &str) -> R {
        std::fs::create_dir_all(dir.join(".kapel/template"))?;
        let project = "name = \"p\"\nplan = \"plan.toml\"\nrequirements = \"r.md\"\nmain_branch = \"main\"\nunits_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\nroles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let diagram = format!("text = \"{text}\"\nbaseline = {structure_baseline}");
        let structure = format!("[system_in_environment]\n{diagram}\n[major_parts]\n{diagram}");
        for (name, text) in [
            (".kapel/project.toml", project),
            ("plan.toml", "wave = 1"),
            ("r.md", ""),
            (".kapel/template/structure.toml", &structure),
        ] {
            std::fs::write(dir.join(name), text)?;
        }
        Ok(())
    }

    #[test]
    fn a_file_tied_to_the_old_baseline_gives_none_and_one_tied_to_the_new_gives_the_event() -> R {
        let (dir, mut core) = setup("rerun")?;
        baseline(&mut core, 2, &view_why("view-1"))?;
        write(&dir, 1)?;
        assert_eq!(rerun(&dir, core.events_after(0), who())?, None);
        write(&dir, 2)?;
        let event = rerun(&dir, core.events_after(0), who())?.ok_or("event")?;
        assert_eq!(event.kind, KIND);
        assert_eq!(
            event.data,
            Some(serde_json::json!({"baseline": 2, "requirements": [1, 3]}))
        );
        write_text(&dir, 2, "")?;
        assert_eq!(rerun(&dir, core.events_after(0), who())?, None);
        core.record(event)?;
        assert_eq!(rerun(&dir, core.events_after(0), who())?, None);
        assert_eq!(stale("p", core.events_after(0)), None);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_reviewed_form_refuses_with_reasons_or_gives_the_event_and_the_session_and_resets_the_rounds() -> R {
        use crate::basereviewrounds::{STRUCTURE_FAILED, structure_failed_rounds};
        use crate::wire_rebaseline::tests::stand_in;
        use kapel_project::steplog::step_event;
        let (dir, mut core) = setup("reviewed")?;
        baseline(&mut core, 2, &view_why("view-1"))?;
        write(&dir, 2)?;
        let failed = Event {
            kind: STRUCTURE_FAILED.into(),
            ..step_event("p", Step::Structure, who())
        };
        core.record(failed)?;
        for verdict in ["fail", "pass"] {
            let env = stand_in(&dir, verdict)?;
            let mut journal = Vec::new();
            let result = rerun_reviewed(&dir, core.events_after(0), who(), &env, &mut journal);
            let kinds: Vec<_> = journal.iter().map(|e| e.kind.as_str()).collect();
            assert_eq!(kinds, ["session_created", "session_init", "session_result"]);
            match result {
                Ok(event) => {
                    let event = event.ok_or("event")?;
                    assert_eq!((verdict, event.kind.as_str()), ("pass", KIND));
                    assert_eq!(structure_failed_rounds(core.events_after(0), "p"), 1);
                    core.record(event)?;
                }
                Err(error) => assert!(verdict == "fail" && error.starts_with(REVIEW_FAILED), "{error}"),
            }
        }
        assert_eq!(structure_failed_rounds(core.events_after(0), "p"), 0);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_owner_yes_on_the_hash_of_the_file_gives_the_event_without_a_review() -> R {
        use crate::basereviewrounds::STRUCTURE_FAILED;
        use crate::wire_rebaseline::tests::stand_in;
        use kapel_wire::word::word_event;
        use kapel_word::{OwnerWord, Subject, WordKind};
        let (dir, mut core) = setup("accepted")?;
        baseline(&mut core, 2, &view_why("view-1"))?;
        write(&dir, 2)?;
        core.record(Event {
            kind: STRUCTURE_FAILED.into(),
            ..step_event("p", Step::Structure, who())
        })?;
        let text = std::fs::read_to_string(dir.join(".kapel/template/structure.toml"))?;
        let yes = |digest: String| OwnerWord {
            kind: WordKind::Version,
            text: "yes".into(),
            subject: Subject {
                project: "p".into(),
                target: structure_target(&digest),
            },
            at_ms: 1,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: None,
        };
        let env = stand_in(&dir, "fail")?;
        let mut journal = Vec::new();
        core.record(word_event(&yes("0".into())))?;
        let other = rerun_reviewed(&dir, core.events_after(0), who(), &env, &mut journal);
        assert!(other.is_err_and(|e| e.starts_with(REVIEW_FAILED)));
        journal.clear();
        core.record(word_event(&yes(format!("{:x}", Sha256::digest(&text)))))?;
        let event = rerun_reviewed(&dir, core.events_after(0), who(), &env, &mut journal)?.ok_or("event")?;
        assert_eq!(event.kind, KIND);
        let review = event.data.as_ref().and_then(|d| d["review"].as_str());
        assert_eq!(review, Some("accepted by the owner after 1 failed rounds"));
        assert!(journal.is_empty());
        Ok(())
    }
}
