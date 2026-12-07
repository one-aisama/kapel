//! The owner's changed view: the request is recorded verbatim, a confirmed retelling parks the affected units (R-046).

use crate::backend::registered;
use crate::live::Live;
use crate::withdrawunit::close_open_sessions;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Recorded;
use kapel_link::Done;
use kapel_plan::PlanFile;
use kapel_wire::centerapply::ApplyError;
use kapel_wire::centerplan::with_cuts;
use kapel_wire::viewchange::{record_request, view_record};
use kapel_wire::viewimpact::apply_view;
use kapel_word::{InboxItem, InboxKind};

fn refusal(error: ApplyError) -> Refusal {
    match error {
        ApplyError::Refused(why) => Refusal::Refused(why),
        other => Refusal::Unavailable(other.to_string()),
    }
}

/// Records the owner's request for a changed view of a registered project. A refusal records nothing.
pub fn change(core: &mut Core, project: &str, text: &str) -> Result<Done, Refusal> {
    if !registered(core.events_after(0), project) {
        return Err(Refusal::Refused(format!("no project {project}")));
    }
    record_request(core, project, text).map_err(refusal)?;
    let seq = core.events_after(0).last().map(|r| r.event().seq);
    Ok(Done { seq })
}

/// The view id whose recorded retelling this inbox item asks the owner to confirm, if it is such an item.
pub fn asked_view<'a>(events: &[Recorded], item: &'a InboxItem) -> Option<&'a str> {
    let id = item.id.strip_suffix("-confirm")?;
    if item.kind != InboxKind::ViewQuestion {
        return None;
    }
    let record = view_record(events, &item.project, id)?;
    (record.target() == item.subject).then_some(id)
}

/// Applies the view the owner said yes to and stops the open sessions of the units it parked.
pub fn confirmed(
    core: &mut Core,
    live: &mut impl Live,
    plan: &PlanFile,
    project: &str,
    id: &str,
) -> Result<(), Refusal> {
    let plan = with_cuts(plan, core.events_after(0), project);
    for unit in apply_view(core, project, &plan, id).map_err(refusal)? {
        close_open_sessions(live, core.events_after(0), project, &unit);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::pages::Pages;
    use kapel_journal::State;
    use kapel_link::{Action, Reply};
    use kapel_model::{Role, UnitStatus};
    use kapel_plan::{MoveProof, parse_plan};
    use kapel_wire::status::record_move_in;
    use kapel_wire::viewchange::{pending, record_retelling};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_changed_view_is_recorded_verbatim_and_refusals_record_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-viewaction-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let registration = json!({"seq": 0, "kind": "project_registered", "project": "p",
            "who": {"role": "program"}, "data": data});
        core.record(serde_json::from_value(registration)?)?;
        let mut backend = Backend::new(NoLive);
        let send = |project: &str, text: &str| Action::ChangeView {
            project: project.into(),
            text: text.into(),
        };
        let before = core.events_after(0).len();
        for (project, text) in [("q", "new"), ("p", " \n")] {
            let answer = backend.act(&mut core, &send(project, text));
            assert!(matches!(answer, Err(Refusal::Refused(_))), "{answer:?}");
        }
        assert_eq!(core.events_after(0).len(), before);
        let text = " a new view\n";
        let done = backend.act(&mut core, &send("p", text));
        let done = done.map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0);
        assert_eq!(events.len(), before + 1);
        let event = events[before].event();
        assert_eq!(
            (event.kind.as_str(), done.seq),
            ("view_change_requested", Some(event.seq))
        );
        let open = pending(events, "p");
        assert_eq!(open.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), [text]);
        Ok(())
    }

    #[test]
    fn a_failed_view_change_is_told_without_debug_names() {
        let told = refusal(ApplyError::Failed("the disk is full".to_string()));
        assert!(
            matches!(&told, Refusal::Unavailable(why) if why == "the disk is full"),
            "{told:?}"
        );
    }

    /// Gives its plan and keeps the sessions to close.
    struct Spy(Option<PlanFile>, Vec<String>);

    impl Live for Spy {
        fn plan(&mut self, _project: &str) -> Option<PlanFile> {
            self.0.clone()
        }
        fn close_sessions(&mut self, numbers: &[String]) {
            self.1.extend_from_slice(numbers);
        }
    }

    #[test]
    fn a_yes_on_a_retelling_parks_only_the_affected_unit_and_closes_only_its_session() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-viewyes-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let proof = MoveProof {
            merged: false,
            full_run_green: false,
        };
        let mut text =
            "wave=1\nitem=[{id='A',title='t',wave=1,parent=['R-046']},{id='B',title='t',wave=1,parent=['R-001']}]\n"
                .to_string();
        for (number, unit, item) in [("1", "U-1", "A"), ("2", "U-2", "B")] {
            text += &format!("[[unit]]\nid='{unit}'\nitem='{item}'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n");
            for to in [UnitStatus::InList, UnitStatus::Running] {
                record_move_in(&mut core, "p", unit, to, Role::Program, &proof).map_err(|e| format!("{e:?}"))?;
            }
            let data = json!({
                "number": number, "device": "d", "folder": "f", "role": "executor", "model": "m",
                "effort": "low", "permissions": "plan", "variant": "executor",
                "system": {"name": "web", "package_version": "1"}, "resumes": null,
            });
            let who = json!({"role": "program", "session": number});
            let created = json!({"seq": 0, "kind": "session_created", "project": "p", "unit": unit,
                "who": who, "data": data});
            core.record(serde_json::from_value(created)?)?;
        }
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let mut backend = Backend::new(Spy(None, Vec::new()));
        for (index, said) in [(1, "No"), (0, "Yes")] {
            let id = record_request(&mut core, "p", "new").map_err(|e| format!("{e:?}"))?;
            record_retelling(&mut core, "p", &id, "retold", &[46]).map_err(|e| format!("{e:?}"))?;
            let reply = Reply::Choice {
                index,
                text: said.into(),
            };
            let answer = Action::Answer {
                notification: format!("inbox/{id}-confirm"),
                reply,
            };
            if said == "Yes" {
                // Without a plan nothing is recorded and the item keeps waiting.
                let held = core.events_after(0).len();
                let refused = backend.act(&mut core, &answer);
                assert!(matches!(refused, Err(Refusal::Unavailable(_))), "{refused:?}");
                assert_eq!(core.events_after(0).len(), held);
            }
            backend.live.0 = Some(plan.clone());
            backend.act(&mut core, &answer).map_err(|e| format!("{e:?}"))?;
            let state = State::from_events(core.events_after(0));
            let first = if said == "Yes" {
                UnitStatus::WaitsAnswer
            } else {
                UnitStatus::Running
            };
            assert_eq!(state.status_in("p", "U-1"), Some(first));
            assert_eq!(state.status_in("p", "U-2"), Some(UnitStatus::Running));
            assert_eq!(backend.live.1.len(), usize::from(said == "Yes"));
            backend.live.0 = None;
        }
        assert_eq!(backend.live.1, ["1"]);
        Ok(())
    }
}
