//! A changed view of the owner in the journal: request, retelling and confirmation item (R-046, R-020).

use crate::base::draft_in;
use crate::centerapply::ApplyError;
use crate::inbox::record_item;
use kapel_core::core::Core;
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_reqs::redirect::ViewRecord;
use kapel_word::InboxItem;
use serde::Deserialize;
use serde_json::{Value, json};

const REQUESTED: &str = "view_change_requested";
const RECORDED: &str = "view_recorded";

/// A view change the owner asked for, with their text verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ViewRequest {
    pub id: String,
    pub text: String,
}

/// What a `view_recorded` event holds beside its id and target.
#[derive(Deserialize)]
struct Told {
    text: String,
    retelling: String,
    requirements: Vec<u16>,
}

fn own<'a>(events: &'a [Recorded], project: &'a str, kind: &'a str) -> impl Iterator<Item = &'a Event> {
    let all = events.iter().map(Recorded::event);
    all.filter(move |e| e.project == project && e.kind == kind)
}

fn recorded<'a>(events: &'a [Recorded], project: &'a str, id: &str) -> Option<&'a Value> {
    let mut data = own(events, project, RECORDED).filter_map(|e| e.data.as_ref());
    data.find(|d| d["id"] == id)
}

/// Records the owner's request for a changed view and returns its id; blank text is refused.
pub fn record_request(core: &mut Core, project: &str, text: &str) -> Result<String, ApplyError> {
    if text.trim().is_empty() {
        return Err(ApplyError::Refused("the text of the view is blank".to_string()));
    }
    let id = format!("view-{}", own(core.events_after(0), project, REQUESTED).count() + 1);
    let data = json!({"id": id, "text": text});
    core.record(draft_in(project, REQUESTED, Role::Owner, None, data))?;
    Ok(id)
}

/// The requests of the project that have no recorded retelling, in journal order.
pub fn pending(events: &[Recorded], project: &str) -> Vec<ViewRequest> {
    own(events, project, REQUESTED)
        .filter_map(|e| ViewRequest::deserialize(e.data.as_ref()?).ok())
        .filter(|request| recorded(events, project, &request.id).is_none())
        .collect()
}

/// Records the center's retelling of a pending request and, in the same batch, the item that asks to confirm it.
pub fn record_retelling(
    core: &mut Core,
    project: &str,
    id: &str,
    retelling: &str,
    requirements: &[u16],
) -> Result<(), ApplyError> {
    let request = pending(core.events_after(0), project).into_iter().find(|r| r.id == id);
    let request = request.ok_or_else(|| ApplyError::Refused(format!("no pending view request {id}")))?;
    let record = ViewRecord::new(Role::Center, id, &request.text, retelling, requirements)
        .map_err(|e| ApplyError::Refused(format!("{e:?}")))?;
    let target = record.target();
    let title = format!("Changed view: {retelling}");
    let options = vec!["Yes".to_string(), "No".to_string()];
    let item = InboxItem::question(&format!("{id}-confirm"), project, &title, &target, options, 0, None)
        .map_err(|e| ApplyError::Refused(format!("{e:?}")))?;
    let data = json!({"id": id, "text": request.text, "retelling": retelling,
        "requirements": requirements, "target": target});
    core.batch(|core| {
        core.record(draft_in(project, RECORDED, Role::Center, None, data))?;
        record_item(core, &item)?;
        Ok(())
    })
}

/// The record of a view id, rebuilt from the journal; none while no retelling of it is recorded.
pub fn view_record(events: &[Recorded], project: &str, id: &str) -> Option<ViewRecord> {
    let told = Told::deserialize(recorded(events, project, id)?).ok()?;
    ViewRecord::new(Role::Center, id, &told.text, &told.retelling, &told.requirements).ok()
}

/// The text of each parent a view or a declined version gives a plan item, as (parent, text): the views first, then the declined versions.
pub fn journal_parents(events: &[Recorded], project: &str) -> Vec<(String, String)> {
    let views = own(events, project, RECORDED).filter_map(|e| {
        let told = Told::deserialize(e.data.as_ref()?).ok()?;
        let id = e.data.as_ref()?["id"].as_str()?;
        let changed: Vec<String> = told.requirements.iter().map(|n| format!("R-{n:03}")).collect();
        let text = format!(
            "The owner's words: {}\nConfirmed retelling: {}\nChanged requirements: {}",
            told.text,
            told.retelling,
            changed.join(", ")
        );
        Some((format!("view:{id}"), text))
    });
    let declined = own(events, project, "version_declined").filter_map(|e| {
        let data = e.data.as_ref()?;
        let (version, reason) = (data["version"].as_str()?, data["reason"].as_str()?);
        Some((
            format!("version:{version}"),
            format!("The owner declined version {version}: {reason}"),
        ))
    });
    views.chain(declined).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox::waiting_from_events;
    use crate::testdir::TestDir;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    #[test]
    fn a_request_and_its_retelling_give_the_events_and_the_waiting_item() -> R {
        let dir = TestDir::new("viewchange", "told")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let text = " a \"new\" view\n";
        let first = record_request(&mut core, "web", text).map_err(|e| format!("{e:?}"))?;
        let second = record_request(&mut core, "web", "more").map_err(|e| format!("{e:?}"))?;
        let other = record_request(&mut core, "other", "else").map_err(|e| format!("{e:?}"))?;
        assert_eq!([&first, &second, &other], ["view-1", "view-2", "view-1"]);
        let open = pending(core.events_after(0), "web");
        assert_eq!(open.iter().map(|r| &r.id).collect::<Vec<_>>(), [&first, &second]);
        assert_eq!(open[0].text, text);
        let asked = core.events_after(0)[1].event();
        assert_eq!((asked.kind.as_str(), asked.who.role), (REQUESTED, Role::Owner));
        assert_eq!(asked.data, Some(json!({"id": "view-1", "text": text})));
        record_retelling(&mut core, "web", &first, "retold", &[46, 20]).map_err(|e| format!("{e:?}"))?;
        let events = core.events_after(0);
        assert_eq!(pending(events, "web"), open[1..]);
        assert_eq!(pending(events, "other").len(), 1);
        let record = ViewRecord::new(Role::Center, &first, text, "retold", &[46, 20]);
        let record = record.map_err(|e| format!("{e:?}"))?;
        let rebuilt = view_record(events, "web", &first).ok_or("no record")?;
        assert_eq!(rebuilt, record);
        assert_eq!(view_record(events, "other", &first), None);
        let told = events[4].event();
        assert_eq!((told.kind.as_str(), told.who.role), (RECORDED, Role::Center));
        let want = json!({"id": first, "text": text, "retelling": "retold",
            "requirements": [46, 20], "target": record.target()});
        assert_eq!(told.data, Some(want));
        let item = events[5].event().data.as_ref().ok_or("no item")?;
        assert_eq!(item["subject"], record.target());
        assert_eq!(
            (&item["options"], &item["recommended"]),
            (&json!(["Yes", "No"]), &json!(0))
        );
        let waiting = waiting_from_events(events);
        let got = waiting.iter().map(|w| (w.id.as_str(), w.kind.as_str(), &w.waits_unit));
        assert_eq!(got.collect::<Vec<_>>(), [("view-1-confirm", "view_question", &None)]);
        assert!(waiting[0].title.contains("retold"));
        Ok(())
    }

    #[test]
    fn refused_requests_and_retellings_record_nothing() -> R {
        let dir = TestDir::new("viewchange", "refused")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for text in ["one", "two"] {
            record_request(&mut core, "web", text).map_err(|e| format!("{e:?}"))?;
        }
        record_retelling(&mut core, "web", "view-1", "retold", &[46]).map_err(|e| format!("{e:?}"))?;
        let before = core.events_after(0).len();
        assert!(matches!(
            record_request(&mut core, "web", " \n"),
            Err(ApplyError::Refused(_))
        ));
        let rows: [(&str, &str, &str, &[u16]); 5] = [
            ("web", "view-9", "r", &[46]),
            ("other", "view-2", "r", &[46]),
            ("web", "view-1", "r", &[46]),
            ("web", "view-2", " ", &[46]),
            ("web", "view-2", "r", &[]),
        ];
        for (project, id, retelling, requirements) in rows {
            let refused = record_retelling(&mut core, project, id, retelling, requirements);
            assert!(matches!(refused, Err(ApplyError::Refused(_))), "{project} {id}");
        }
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn views_and_declined_versions_give_parents_with_texts() -> R {
        let dir = TestDir::new("viewchange", "parents")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_request(&mut core, "web", "new view").map_err(|e| format!("{e:?}"))?;
        record_retelling(&mut core, "web", "view-1", "retold", &[46, 20]).map_err(|e| format!("{e:?}"))?;
        let no = json!({"version": "0.2.0", "reason": "too slow"});
        core.record(draft_in("web", "version_declined", Role::Program, None, no.clone()))?;
        core.record(draft_in("other", "version_declined", Role::Program, None, no))?;
        let got = journal_parents(core.events_after(0), "web");
        let view = "The owner's words: new view\nConfirmed retelling: retold\nChanged requirements: R-046, R-020";
        let no = "The owner declined version 0.2.0: too slow";
        assert_eq!(
            got,
            [
                ("view:view-1".to_string(), view.to_string()),
                ("version:0.2.0".to_string(), no.to_string())
            ]
        );
        assert!(journal_parents(core.events_after(0), "none").is_empty());
        Ok(())
    }
}
