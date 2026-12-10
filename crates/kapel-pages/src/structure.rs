//! The Structure tab of a project: its parts, their works and the journal of finished works (R-127).

use crate::jobs::jobs;
use kapel_journal::state::STATUS_KIND;
use kapel_journal::{Recorded, State};
use kapel_link::{FinishedWork, Job, JobKind, JobState, Part, PartState, Structure, Work};
use kapel_model::{ItemStatus, Role, UnitStatus};
use kapel_plan::{Item, ItemOutcome, PlanFile, Unit};
use kapel_sessions::oldestopen::requests;
use kapel_wire::itemstatus;
use serde::Deserialize;
use std::cmp::Reverse;
use std::collections::BTreeMap;

fn is_finished(status: UnitStatus) -> bool {
    matches!(status, UnitStatus::Merged | UnitStatus::Done)
}

/// The parts are the plan items in plan order; unit statuses are read for the project.
pub fn structure(plan: &PlanFile, project: &str, events: &[Recorded]) -> Structure {
    let state = State::from_events(events);
    let statuses = itemstatus::of(plan, events, project);
    let active = jobs(events, Some(project)).active;
    let waits = |unit: &str| waits(events, &active, project, unit);
    let reason = |unit: &str| {
        let mut own = events.iter().map(Recorded::event).rev();
        let wait = own.find(|e| e.kind == "run_waits" && e.project == project && e.unit.as_deref() == Some(unit));
        wait.and_then(|e| e.data.as_ref()?["reason"].as_str().map(str::to_owned))
    };
    let parts = plan.items.iter().map(|item| {
        let mut held = statuses.iter().filter(|(id, _)| *id == item.id);
        let held = held.find(|(_, s)| matches!(s, ItemStatus::Dropped | ItemStatus::Postponed));
        if let Some((_, status)) = held {
            return held_part(item, *status, project, events);
        }
        let own = plan.units.iter().filter(|unit| unit.item == item.id);
        part(item, own, project, &state, (waits, reason), word(item, project, events))
    });
    Structure {
        parts: parts.collect(),
        finished: finished(plan, project, events),
    }
}

/// The reason of the latest override the owner gave on the item.
fn word(item: &Item, project: &str, events: &[Recorded]) -> Option<String> {
    let newest_first = events.iter().rev().map(Recorded::event);
    let mut own =
        newest_first.filter(|e| e.kind == "item_outcome" && e.project == project && e.who.role == Role::Owner);
    let data = own.find_map(|e| {
        let data = e.data.as_ref()?;
        (data["item"] == item.id.as_str() && data["outcome"] == "override").then_some(data)
    })?;
    data["reason"].as_str().map(str::to_string)
}

/// A withdrawn or deferred item stays visible as one work of its own, with the reason of its latest outcome (R-044).
fn held_part(item: &Item, status: ItemStatus, project: &str, events: &[Recorded]) -> Part {
    let newest_first = events.iter().rev().map(Recorded::event);
    let outcomes = newest_first.filter(|e| e.kind == "item_outcome" && e.project == project);
    let mut own = outcomes.filter_map(|e| e.data.as_ref().filter(|data| data["item"] == item.id.as_str()));
    // An item whose units were all dropped may have no outcome, and so no reason.
    let reason = own.next().and_then(|data| data["reason"].as_str());
    let title = reason.map_or_else(|| item.title.clone(), |reason| format!("{}: {reason}", item.title));
    let work = Work {
        id: item.id.clone(),
        title,
        status: serde_json::json!(status).as_str().unwrap_or_default().to_string(),
        word: word(item, project, events),
        wait: None,
    };
    Part {
        name: item.title.clone(),
        view: item.view,
        state: PartState::Idle,
        works: vec![work],
        parts: Vec::new(),
    }
}

/// What an unfinished unit waits for: the answer to its executor's question, else the start of its latest run.
fn waits(events: &[Recorded], active: &[Job], project: &str, unit: &str) -> Option<&'static str> {
    let own = || {
        let events = events.iter().map(Recorded::event).enumerate().rev();
        events.filter(|(_, e)| e.project == project && e.unit.as_deref() == Some(unit))
    };
    let mut talk = own().filter(|(_, e)| matches!(e.kind.as_str(), "executor_question" | "executor_question_answered"));
    // A question waits only while its request is open: a refusal or the end of the turn or session closes it too.
    let open = talk.next().is_some_and(|(index, e)| {
        let session = e.data.as_ref().and_then(|data| data["session"].as_str());
        e.kind == "executor_question"
            && session.is_some_and(|number| {
                let asked = requests(events, number);
                asked.iter().any(|r| r.note == Some(index) && !r.closed)
            })
    });
    if open {
        return Some("waits_answer");
    }
    let latest = own().find(|(_, e)| e.kind == "run_queued")?.1.run.as_deref()?;
    let queued = active
        .iter()
        .any(|job| job.kind == JobKind::Run && job.id == latest && job.state == JobState::Waiting);
    queued.then_some("waits_run")
}

fn part<'a>(
    item: &Item,
    units: impl Iterator<Item = &'a Unit>,
    project: &str,
    state: &State,
    (waits, reason): (impl Fn(&str) -> Option<&'static str>, impl Fn(&str) -> Option<String>),
    word: Option<String>,
) -> Part {
    let mut works = Vec::new();
    let mut in_progress = false;
    for unit in units {
        let status = state.status_in(project, &unit.id);
        if status.is_some_and(|status| is_finished(status) || status == UnitStatus::Dropped) {
            continue;
        }
        // Of the statuses of a work in the tree, only "in list" is not in progress (R-040).
        in_progress |= status.is_some_and(|status| status != UnitStatus::InList);
        let machine_name = serde_json::json!(status.unwrap_or(UnitStatus::InList));
        let waits = waits(&unit.id).filter(|_| status != Some(UnitStatus::Stuck));
        let shown = waits.or_else(|| machine_name.as_str());
        let wait = reason(&unit.id).filter(|_| shown == Some("waits_slot"));
        works.push(Work {
            id: unit.id.clone(),
            title: unit.title.clone(),
            status: shown.unwrap_or_default().to_string(),
            word: word.clone(),
            wait,
        });
    }
    let state = match (in_progress, works.is_empty()) {
        (true, _) => PartState::InProgress,
        (false, false) => PartState::Waiting,
        (false, true) => PartState::Idle,
    };
    Part {
        name: item.title.clone(),
        view: item.view,
        state,
        works,
        parts: Vec::new(),
    }
}

/// The entry of an item whose latest outcome withdrew or deferred it (R-044), as of that event.
fn held_work(item: &Item, project: &str, events: &[Recorded]) -> Option<FinishedWork> {
    let newest_first = events.iter().rev();
    let mut own = newest_first.filter(|rec| rec.event().kind == "item_outcome" && rec.event().project == project);
    let (rec, data) = own.find_map(|rec| {
        let data = rec
            .event()
            .data
            .as_ref()
            .filter(|data| data["item"] == item.id.as_str())?;
        Some((rec, data))
    })?;
    let outcome = match ItemOutcome::deserialize(data.get("outcome")?).ok()? {
        ItemOutcome::Withdraw => "removed",
        ItemOutcome::Defer => "postponed",
        _ => return None,
    };
    let name = data["reason"]
        .as_str()
        .map_or_else(|| item.title.clone(), |r| format!("{}: {r}", item.title));
    Some(FinishedWork {
        unit: item.id.clone(),
        name,
        at_ms: rec.at_ms(),
        outcome: outcome.to_string(),
    })
}

/// Newest first; the time is that of the move into merged or done, not of a later move between them.
fn finished(plan: &PlanFile, project: &str, events: &[Recorded]) -> Vec<FinishedWork> {
    let mut since: BTreeMap<&str, (u64, UnitStatus)> = BTreeMap::new();
    for rec in events {
        let event = rec.event();
        if event.kind != STATUS_KIND {
            continue;
        }
        let status = event.data.as_ref().and_then(|data| data.get("status"));
        let status = status.and_then(|value| serde_json::from_value::<UnitStatus>(value.clone()).ok());
        let (Some(unit), Some(status)) = (event.unit.as_deref(), status) else {
            continue;
        };
        if is_finished(status) {
            since.entry(unit).or_insert((rec.at_ms(), status));
        } else {
            since.remove(unit);
        }
    }
    let mut journal: Vec<FinishedWork> = plan
        .units
        .iter()
        .filter_map(|unit| {
            let (at_ms, status) = *since.get(unit.id.as_str())?;
            Some(FinishedWork {
                unit: unit.id.clone(),
                name: unit.title.clone(),
                at_ms,
                outcome: serde_json::json!(status).as_str().unwrap_or_default().to_string(),
            })
        })
        .collect();
    journal.extend(plan.items.iter().filter_map(|item| held_work(item, project, events)));
    journal.sort_by_key(|work| Reverse(work.at_ms));
    journal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planoutcome::give;
    use kapel_core::core::Core;
    use serde_json::json;
    use std::path::PathBuf;
    use std::time::Duration;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// Records a status event and returns its time; the pause makes the next time a later one.
    fn put(core: &mut Core, unit: &str, status: &str) -> Result<u64, Box<dyn std::error::Error>> {
        std::thread::sleep(Duration::from_millis(2));
        let event = json!({"seq": 0, "kind": STATUS_KIND, "project": "p", "who": {"role": "program"},
            "unit": unit, "data": {"status": status}});
        Ok(core.record(serde_json::from_value(event)?)?.at_ms())
    }

    #[test]
    fn a_finished_work_moves_to_the_journal_and_part_states_follow_the_works() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-structure-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut text = "wave = 1\n".to_string();
        for (id, title) in [("P-2", "Second"), ("P-1", "First")] {
            text += &format!("[[item]]\nid = '{id}'\ntitle = '{title}'\nwave = 1\n");
        }
        for (id, item) in [("U-1", "P-2"), ("U-2", "P-2"), ("U-3", "P-1")] {
            text += &format!("[[unit]]\nid = '{id}'\nitem = '{item}'\ntitle = 'T {id}'\n");
            text += "files = []\nsize = 1\nwhat = 'w'\n";
        }
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        // One line for each part, and the journal.
        let view = |core: &Core| {
            let page = structure(&plan, "p", core.events_after(0));
            let parts = page.parts.into_iter().map(|part| {
                let works = part.works.into_iter();
                let works: Vec<String> = works.map(|w| format!("{} {} {}", w.id, w.title, w.status)).collect();
                format!("{} {:?}: {}", part.name, part.state, works.join(", "))
            });
            let journal = page.finished.into_iter().map(|work| (work.unit, work.name, work.at_ms));
            (parts.collect::<Vec<_>>(), journal.collect::<Vec<_>>())
        };
        let parts = |second: &str, first: &str| vec![format!("Second {second}"), format!("First {first}")];
        let waiting = "Waiting: U-3 T U-3 in_list";

        put(&mut core, "U-1", "running")?;
        let second = "InProgress: U-1 T U-1 running, U-2 T U-2 in_list";
        assert_eq!(view(&core), (parts(second, waiting), vec![]));
        // The finished work leaves the tree; the later move to done keeps the time of the merge.
        let merged = put(&mut core, "U-1", "merged")?;
        put(&mut core, "U-1", "done")?;
        let second = "Waiting: U-2 T U-2 in_list";
        let journal = vec![("U-1".to_string(), "T U-1".to_string(), merged)];
        assert_eq!(view(&core), (parts(second, waiting), journal));
        // A rolled back work returns to the tree; merged again, it is dated anew and listed first.
        put(&mut core, "U-1", "rolled_back")?;
        let other = put(&mut core, "U-3", "done")?;
        put(&mut core, "U-2", "dropped")?;
        let second = "InProgress: U-1 T U-1 rolled_back";
        let idle = "Idle: ";
        let journal = vec![("U-3".to_string(), "T U-3".to_string(), other)];
        assert_eq!(view(&core), (parts(second, idle), journal));
        let again = put(&mut core, "U-1", "merged")?;
        let journal = vec![
            ("U-1".to_string(), "T U-1".to_string(), again),
            ("U-3".to_string(), "T U-3".to_string(), other),
        ];
        assert_eq!(view(&core), (parts(idle, idle), journal));
        Ok(())
    }

    #[test]
    fn withdrawn_and_deferred_items_are_journalled_with_their_outcome_unless_lifted() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-structure-held-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut text = "wave = 1\n".to_string();
        for id in ["P-1", "P-2", "P-3"] {
            text += &format!("[[item]]\nid = '{id}'\ntitle = 'I {id}'\nwave = 1\n");
        }
        text += "[[unit]]\nid = 'U-1'\nitem = 'P-1'\ntitle = 'T'\nfiles = []\nsize = 1\nwhat = 'w'\n";
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let merged = put(&mut core, "U-1", "merged")?;
        let mut outcome = |item: &str, outcome: &str, reason: &str| -> Result<u64, Box<dyn std::error::Error>> {
            std::thread::sleep(Duration::from_millis(2));
            let data = json!({"item": item, "outcome": outcome, "reason": reason});
            let event =
                json!({"seq": 0, "kind": "item_outcome", "project": "p", "who": {"role": "program"}, "data": data});
            Ok(core.record(serde_json::from_value(event)?)?.at_ms())
        };
        let deferred = outcome("P-2", "defer", "later")?;
        outcome("P-3", "defer", "")?;
        outcome("P-3", "override", "")?;
        let removed = outcome("P-1", "withdraw", "gone")?;
        let page = structure(&plan, "p", core.events_after(0));
        let journal: Vec<_> = page
            .finished
            .into_iter()
            .map(|w| (w.unit, w.name, w.at_ms, w.outcome))
            .collect();
        let unit = |id: &str, name: &str, at: u64, out: &str| (id.to_string(), name.to_string(), at, out.to_string());
        // P-3 was deferred and overridden at once: the latest outcome is not a hold.
        let want = vec![
            unit("P-1", "I P-1: gone", removed, "removed"),
            unit("P-2", "I P-2: later", deferred, "postponed"),
            unit("U-1", "T", merged, "merged"),
        ];
        assert_eq!(journal, want);
        Ok(())
    }

    #[test]
    fn a_part_of_an_item_with_the_owner_view_is_marked_also_when_held() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-structure-view-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut text = "wave = 1\n".to_string();
        for (id, view) in [("P-1", "view = true\n"), ("P-2", ""), ("P-3", "view = true\n")] {
            text += &format!("[[item]]\nid = '{id}'\ntitle = '{id}'\nwave = 1\n{view}");
        }
        text += "[[unit]]\nid = 'U-3'\nitem = 'P-3'\ntitle = 'T'\nfiles = []\nsize = 1\nwhat = 'w'\n";
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        put(&mut core, "U-3", "dropped")?;
        let page = structure(&plan, "p", core.events_after(0));
        let marks: Vec<_> = page
            .parts
            .iter()
            .map(|p| (p.name.as_str(), p.view, p.works.len()))
            .collect();
        assert_eq!(marks, [("P-1", true, 0), ("P-2", false, 0), ("P-3", true, 1)]);
        Ok(())
    }

    #[test]
    fn the_owner_word_on_a_work_is_on_the_page_of_a_reopened_core() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-structure-word-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let journal = dir.0.join("j.jsonl");
        let mut core = Core::open(&journal)?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let registration = json!({"seq": 0, "kind": "project_registered", "project": "p",
            "who": {"role": "program"}, "data": data});
        core.record(serde_json::from_value(registration)?)?;
        let mut text = "wave = 1\n[[item]]\nid = 'P-1'\ntitle = 'I'\nwave = 1\n".to_string();
        text += "[[unit]]\nid = 'U-1'\nitem = 'P-1'\ntitle = 'T'\nfiles = []\nsize = 1\nwhat = 'w'\n";
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let shown = |core: &Core| {
            let page = structure(&plan, "p", core.events_after(0));
            let work = &page.parts[0].works[0];
            (work.id.clone(), work.word.clone())
        };
        assert_eq!(shown(&core), ("U-1".to_string(), None));
        for reason in ["first", "second"] {
            give(&mut core, &plan, "p", "U-1", "override", reason, Some("n"), 1).map_err(|e| format!("{e:?}"))?;
        }
        drop(core);
        let mut core = Core::open(&journal)?;
        assert_eq!(shown(&core), ("U-1".to_string(), Some("second".to_string())));
        give(&mut core, &plan, "p", "U-1", "defer", "later", Some("n"), 1).map_err(|e| format!("{e:?}"))?;
        drop(core);
        // The held item keeps the latest override, not the later defer.
        let held = ("P-1".to_string(), Some("second".to_string()));
        assert_eq!(shown(&Core::open(&journal)?), held);
        Ok(())
    }

    #[test]
    fn a_work_that_waits_for_an_answer_or_for_a_run_says_so() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-structure-waits-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let mut text = "wave = 1\n[[item]]\nid = 'P-1'\ntitle = 'I'\nwave = 1\n".to_string();
        text += "[[unit]]\nid = 'U-1'\nitem = 'P-1'\ntitle = 'T'\nfiles = []\nsize = 1\nwhat = 'w'\n";
        let plan = kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        let note = |core: &mut Core, kind: &str, run: Option<&str>| -> R {
            let who = json!({"role": "executor", "session": "1"});
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": who,
                "unit": "U-1", "run": run, "data": {"session": "1"}});
            core.record(serde_json::from_value(event)?)?;
            Ok(())
        };
        let shown = |core: &Core| {
            let page = structure(&plan, "p", core.events_after(0));
            page.parts[0].works[0].status.clone()
        };
        let ask = |core: &mut Core| -> R {
            note(core, "executor_question", None)?;
            note(core, "permission_request", None)
        };
        put(&mut core, "U-1", "running")?;
        ask(&mut core)?;
        assert_eq!(shown(&core), "waits_answer");
        put(&mut core, "U-1", "stuck")?;
        assert_eq!(shown(&core), "stuck");
        put(&mut core, "U-1", "running")?;
        note(&mut core, "executor_question_answered", None)?;
        assert_eq!(shown(&core), "running");
        // The answer then reaches the session, which closes the request.
        note(&mut core, "permission_answered", None)?;
        for close in ["permission_answered", "session_result", "session_dropped"] {
            ask(&mut core)?;
            assert_eq!(shown(&core), "waits_answer");
            note(&mut core, close, None)?;
            assert_eq!(shown(&core), "running", "{close}");
        }
        // The closed question hides no later queued run.
        for end in ["run_started", "run_finished", "run_cancelled"] {
            note(&mut core, "run_queued", Some(end))?;
            assert_eq!(shown(&core), "waits_run");
            note(&mut core, end, Some(end))?;
            assert_eq!(shown(&core), "running", "{end}");
        }
        // A started run given back is queued again; a stuck unit stays stuck.
        note(&mut core, "run_queued", Some("4"))?;
        note(&mut core, "run_started", Some("4"))?;
        note(&mut core, "run_returned", Some("4"))?;
        assert_eq!(shown(&core), "waits_run");
        put(&mut core, "U-1", "stuck")?;
        assert_eq!(shown(&core), "stuck");
        Ok(())
    }
}
