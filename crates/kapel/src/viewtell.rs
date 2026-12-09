//! The text that tells the creation sessions to edit the requirements for a confirmed view (R-046, R-028).

use kapel_journal::Recorded;
use kapel_wire::viewchange::view_record;

use crate::viewpending::pending;

/// The id of the pending view and the message for the sessions; none when no view is pending.
pub fn message(events: &[Recorded], project: &str, requirements_file: &str) -> Option<(String, String)> {
    let view = pending(events, project)?;
    let record = view_record(events, project, &view.id)?;
    let numbers: Vec<String> = record.requirements().iter().map(|n| format!("R-{n:03}")).collect();
    let text = format!(
        "The owner changed the view: {}\nRetelling: {}\nAffected requirements: {}\n\
         Edit these requirements in {requirements_file} with Origin: owner's view; change nothing else.\n\
         The program makes the new baseline.",
        record.text(),
        record.retelling(),
        numbers.join(", ")
    );
    Some((view.id, text))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wire_register::register_event;
    use kapel_core::core::Core;
    use kapel_journal::{Event, Who};
    use kapel_model::Role;
    use kapel_project::card::ProjectKind;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_wire::viewchange::{record_request, record_retelling};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A journal with the view view-1 told and, by the flags, its impact and a baseline entry answering it.
    pub(crate) fn told_view(
        name: &str,
        impact: bool,
        based: bool,
    ) -> Result<(TestDir, Core), Box<dyn std::error::Error>> {
        let dir = TestDir::new("viewtell", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let who = || Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        };
        let (_, registered) = register_event(&[], "p", ProjectKind::New, who())?.ok_or("registered")?;
        core.record(registered)?;
        for step in Step::all().into_iter().take_while(|step| *step != Step::BaseVersion) {
            core.record(step_event("p", step, who()))?;
        }
        let first = json!({"step": Step::BaseVersion, "baseline": 1});
        let id = record_request(&mut core, "p", "Make it blue").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "p", &id, "Blue it is", &[7, 28]).map_err(|e| format!("{e:?}"))?;
        let why = crate::viewpending::view_why(&id);
        let made = json!({"number": 2, "requirements_sha256": "s", "what": "w", "why": why});
        for (kind, data, wanted) in [
            ("project_step_done", first, true),
            ("view_impact", json!({"id": id}), impact),
            ("baseline_made", made, based),
        ] {
            let event = Event {
                kind: kind.into(),
                data: Some(data),
                ..step_event("p", Step::BaseVersion, who())
            };
            if wanted {
                core.record(event)?;
            }
        }
        Ok((dir, core))
    }

    #[test]
    fn the_text_holds_the_words_the_retelling_the_numbers_and_both_sentences() -> R {
        let (_dir, core) = told_view("text", true, false)?;
        let (id, text) = message(core.events_after(0), "p", "docs/req.md").ok_or("no message")?;
        assert_eq!(id, "view-1");
        for part in ["Make it blue", "Blue it is", "R-007, R-028"] {
            assert!(text.contains(part), "{part}");
        }
        assert!(
            text.contains("Edit these requirements in docs/req.md with Origin: owner's view; change nothing else.")
        );
        assert!(text.contains("The program makes the new baseline."));
        Ok(())
    }

    #[test]
    fn no_pending_view_gives_none() -> R {
        let (_dir, core) = told_view("none", false, false)?;
        assert_eq!(message(core.events_after(0), "p", "r.md"), None);
        Ok(())
    }

    #[test]
    fn a_view_with_a_baseline_entry_gives_none() -> R {
        let (_dir, core) = told_view("based", true, true)?;
        assert_eq!(message(core.events_after(0), "p", "r.md"), None);
        Ok(())
    }
}
