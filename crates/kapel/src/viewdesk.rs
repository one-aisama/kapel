//! A view retelling call of the center: start it, record its end, ask once more or give up (R-046, R-014).

use crate::centerlaunch::{CenterParts, launch_session};
use kapel_core::core::Core;
use kapel_core::failures::core_started;
use kapel_journal::{Event, Recorded};
use kapel_sessions::SessionRecord;
use kapel_wire::centerfacts::NO_SHELL;
use kapel_wire::centergap::{record_gaps, split_gaps};
use kapel_wire::inbox::record_item;
use kapel_wire::viewchange::{ViewRequest, pending, record_retelling};
use kapel_word::InboxItem;
use serde::Deserialize;
use serde_json::json;

const GAVE_UP: &str = "view_gave_up";

/// The format of the answer of a center session that retells a view.
pub const FORMAT: &str = r#"Your final text is the first line `DECISION: view`, then one JSON object and nothing after it: your retelling of the new view and the numbers of the requirements it changes:
DECISION: view
{"retelling":"the list is sorted by date","requirements":[12,40]}"#;

/// The open call about a view request.
pub struct ViewCall {
    /// The number of the center session.
    pub number: String,
    /// The id of the view request.
    pub id: String,
    /// Whether the session was asked once more.
    pub nudged: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    retelling: String,
    requirements: Vec<u16>,
}

/// The oldest pending view request of the project that was not given up.
pub fn oldest(events: &[Recorded], project: &str) -> Option<ViewRequest> {
    let gave_up = |id: &str| {
        let mut all = events.iter().map(Recorded::event);
        all.any(|e| e.kind == GAVE_UP && e.project == project && e.data.as_ref().is_some_and(|d| d["id"] == id))
    };
    pending(events, project).into_iter().find(|r| !gave_up(&r.id))
}

/// Starts the center session `number` that retells the pending view `request` on `connection`, in its own folder.
pub fn launch(
    parts: &CenterParts,
    events: &[Recorded],
    number: String,
    request: &ViewRequest,
    connection: Option<String>,
    hand_over: Option<&str>,
) -> Result<SessionRecord, String> {
    let mut prompt = format!(
        "The owner of project {} changed a view. Retell the new view and name the requirements it changes. {NO_SHELL}\n\n\
         The new view, in the owner's words:\n{}\n\nThe requirements document of the project:\n{}\n\n{FORMAT}",
        parts.project.name, request.text, parts.requirements
    );
    if let Some(text) = hand_over {
        prompt = format!("{prompt}\n\n{text}");
    }
    let name = number.clone();
    launch_session(parts, events, number, &name, &request.id, prompt, connection)
}

/// Takes the end of a turn of `call`: the message that asks once more, or none when the call is over.
pub fn settle(core: &mut Core, project: &str, call: &mut ViewCall, is_error: bool, text: &str) -> Option<String> {
    let recorded = if is_error {
        Err(format!("the center's turn failed: {text}"))
    } else {
        record(core, project, call, text)
    };
    let reason = recorded.err()?;
    if !is_error && !call.nudged {
        call.nudged = true;
        return Some(format!("The answer is not accepted: {reason}\n{FORMAT}"));
    }
    give_up(core, project, &call.id, &call.number, &reason);
    None
}

fn record(core: &mut Core, project: &str, call: &ViewCall, text: &str) -> Result<(), String> {
    let (id, number) = (&call.id, &call.number);
    let (gaps, rest) = split_gaps(text)?;
    let rest = rest.strip_prefix("DECISION: view").and_then(|rest| {
        let rest = rest.strip_prefix('\r').unwrap_or(rest);
        rest.strip_prefix('\n')
    });
    let rest = rest.ok_or("the answer needs one line `DECISION: view` before the JSON")?;
    let answer: Answer = serde_json::from_str(rest).map_err(|e| e.to_string())?;
    record_gaps(core, project, number, &gaps).map_err(|e| format!("{e:?}"))?;
    record_retelling(core, project, id, &answer.retelling, &answer.requirements).map_err(|e| format!("{e:?}"))
}

/// Records that the request `id` is given up: it is not tried again.
pub fn give_up(core: &mut Core, project: &str, id: &str, number: &str, reason: &str) {
    let event = Event {
        kind: GAVE_UP.into(),
        project: project.into(),
        data: Some(json!({"id": id, "session": number, "reason": reason})),
        ..core_started(false)
    };
    if let Err(e) = core.record(event) {
        eprintln!("kapel: cannot record the give-up of {id}: {e}");
    }
    tell_owner(core, project, id, reason);
}

/// Raises the owner item that the change of the view was not retold, once per request.
fn tell_owner(core: &mut Core, project: &str, id: &str, reason: &str) {
    let item_id = format!("view-gave-up-{id}");
    let known = core.events_after(0).iter().any(|r| {
        let event = r.event();
        let seen = event.data.as_ref().and_then(|d| d.get("id")).and_then(|v| v.as_str());
        event.kind == "inbox_item_added" && seen == Some(item_id.as_str())
    });
    if known {
        return;
    }
    let title = format!("Your view change was not retold: {reason}; send it again");
    let options = vec!["I will send it again".to_string(), "Drop the change".to_string()];
    let item = InboxItem::question(&item_id, project, &title, id, options, 0, None);
    let item = item.map_err(|e| format!("{e:?}"));
    if let Err(e) = item.and_then(|item| record_item(core, &item).map_err(|e| e.to_string())) {
        eprintln!("kapel: cannot tell the owner that {id} is given up: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_wire::inbox::waiting_from_events;
    use kapel_wire::viewchange::record_request;
    use std::time::{Duration, Instant};

    #[test]
    fn a_good_answer_is_recorded_and_a_twice_bad_one_is_given_up() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-viewdesk", "settle")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let good = "DECISION: view\n{\"retelling\":\"blue\",\"requirements\":[46]}";
        let late = "I've read the requirements.\nDECISION: view\n{\"retelling\":\"blue\",\"requirements\":[46]}";
        let rows = [
            (vec![good], "view_recorded", 0),
            (vec![late], "view_recorded", 0),
            (vec!["no", "no"], "view_gave_up", 1),
        ];
        for (answers, outcome, items) in rows {
            let outcomes = |core: &Core| {
                core.events_after(0)
                    .iter()
                    .filter(|e| e.event().kind == outcome)
                    .count()
            };
            let before = outcomes(&core);
            record_request(&mut core, "demo", "make it blue").map_err(|e| format!("{e:?}"))?;
            let request = oldest(core.events_after(0), "demo").ok_or("no request")?;
            let (number, id, nudged) = ("center-1".to_string(), request.id, false);
            let mut call = ViewCall { number, id, nudged };
            let sent = answers
                .iter()
                .map(|text| settle(&mut core, "demo", &mut call, false, text).is_some());
            let sent: Vec<bool> = sent.collect();
            assert_eq!(sent, [vec![true; answers.len() - 1], vec![false]].concat());
            let events = core.events_after(0);
            assert_eq!(outcomes(&core), before + 1);
            assert_eq!(oldest(events, "demo"), None);
            let mine = |core: &Core| {
                let id = format!("view-gave-up-{}", call.id);
                let waiting = waiting_from_events(core.events_after(0));
                waiting
                    .into_iter()
                    .filter(|i| i.id == id && i.kind == "view_question")
                    .collect::<Vec<_>>()
            };
            let open = mine(&core);
            assert_eq!(open.len(), items);
            if items > 0 {
                assert!(open[0].title.contains("needs one line `DECISION: view`"));
                give_up(&mut core, "demo", &call.id, "center-1", "again");
                assert_eq!(mine(&core).len(), 1);
            }
        }
        Ok(())
    }

    #[test]
    fn a_view_center_starts_in_its_own_folder_with_the_view_and_the_requirements()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-viewdesk", "launch")?;
        let script = format!(
            "note-args\nserve\non\t\tsave-line\t{}\n",
            dir.join("claude.in").display()
        );
        let claude = crate::standin::install(&dir, "claude", &script)?;
        let project = "name='demo'\nplan='p'\nrequirements='r'\nmain_branch='main'\nunits_folder='units'\n\
            required_systems=['linux']\nenv_version='3'\nroles.executor={model='a',effort='low'}\n\
            roles.reviewer={model='b',effort='low'}\n";
        let parts = CenterParts {
            repo: dir.join("repo"),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: "R-046 the list is sorted".into(),
            claude: claude.to_string_lossy().into_owned(),
            host: std::sync::Arc::new(crate::host::Host::new()?),
            pin: None,
        };
        let request = ViewRequest {
            id: "view-1".into(),
            text: "sort it by date".into(),
        };
        let record = launch(&parts, &[], "center-view".into(), &request, Some("a".into()), None)?;
        assert_eq!(
            (record.number.as_str(), record.connection.as_deref()),
            ("center-view", Some("a"))
        );
        assert_eq!(
            std::path::Path::new(&record.folder),
            dir.join("units").join("center-view")
        );
        let wanted = [
            request.text.as_str(),
            parts.requirements.as_str(),
            "DECISION: view",
            NO_SHELL,
        ];
        let seen = || std::fs::read_to_string(dir.join("claude.in")).unwrap_or_default();
        let deadline = Instant::now() + Duration::from_secs(120);
        while !wanted.iter().all(|part| seen().contains(part)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(wanted.iter().all(|part| seen().contains(part)), "{}", seen());
        // The stand-in notes its working folder as the first line, before it reads any input.
        let noted = std::fs::read_to_string(format!("{}.seen", claude.display()))?;
        let started_in = noted.lines().next().ok_or("no folder noted")?;
        assert_eq!(
            std::fs::canonicalize(started_in)?,
            std::fs::canonicalize(&record.folder)?
        );
        parts.host.close(&record.number);
        Ok(())
    }
}
