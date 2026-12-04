//! The owner's changed view: the request is recorded verbatim (R-046).

use crate::backend::registered;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::Recorded;
use kapel_link::Done;
use kapel_wire::centerapply::ApplyError;
use kapel_wire::viewchange::{record_request, view_record};
use kapel_word::{InboxItem, InboxKind};

fn refusal(error: ApplyError) -> Refusal {
    match error {
        ApplyError::Refused(why) => Refusal::Refused(why),
        other => Refusal::Unavailable(format!("{other:?}")),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::pages::Pages;
    use kapel_link::Action;
    use kapel_wire::viewchange::pending;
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
}
