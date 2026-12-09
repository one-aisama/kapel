//! The journal page: the events of a project or unit in journal order, a page at a time (R-098).

use kapel_journal::{Event, Recorded};
use kapel_link::{JournalLine, JournalPage, NoteLine};
use kapel_model::EnvValue;
use serde_json::Value;

/// How many events one page holds.
const PAGE: usize = 200;

fn given(value: Option<&EnvValue<String>>) -> Option<String> {
    value.map(|v| v.value().map_or_else(|| "no data".to_string(), String::clone))
}

fn line(record: &Recorded) -> JournalLine {
    let event = record.event();
    JournalLine {
        seq: event.seq,
        at_ms: record.at_ms(),
        kind: event.kind.clone(),
        project: event.project.clone(),
        unit: event.unit.clone(),
        attempt: event.attempt,
        run: event.run.clone(),
        device: event.device.clone(),
        role: event.who.role.label().to_string(),
        session: event.who.session.clone(),
        harness: given(event.who.env.as_ref()),
        model: given(event.who.model.as_ref()),
        outcome: event.outcome.map(|o| o.label().to_string()),
        commit: event.commit.clone(),
        package_version: event.package_version.clone(),
        cause: event.cause,
        check: (event.kind == "check_triggered")
            .then(|| event.data.as_ref().and_then(|d| d["check"].as_str()))
            .flatten()
            .map(str::to_string),
        no_result_steps: no_result_steps(event),
    }
}

/// The no-result steps of a gate result with their reasons, one `step: reason` line each.
fn no_result_steps(event: &Event) -> Vec<String> {
    let data = event.data.as_ref().filter(|_| event.kind == "gate_result");
    let steps = data.and_then(|d| d["no_result_steps"].as_array()).into_iter().flatten();
    let text = |step: &Value, name: &str| step[name].as_str().unwrap_or_default().to_owned();
    steps
        .map(|s| format!("{}: {}", text(s, "step"), text(s, "reason")))
        .collect()
}

fn note(record: &Recorded) -> NoteLine {
    let event = record.event();
    let field = |name: &str| {
        let value = event.data.as_ref().and_then(|d| d[name].as_str());
        value.unwrap_or("no data").to_string()
    };
    NoteLine {
        at_ms: record.at_ms(),
        unit: event.unit.clone(),
        file: field("file"),
        what: field("what"),
    }
}

/// The newest events below `before_seq` that match the project and the unit, where given.
pub fn page(events: &[Recorded], project: Option<&str>, unit: Option<&str>, before_seq: Option<u64>) -> JournalPage {
    let mut newest = events.iter().rev().filter(|r| {
        let event = r.event();
        before_seq.is_none_or(|before| event.seq < before)
            && project.is_none_or(|p| event.project == p)
            && unit.is_none_or(|u| event.unit.as_deref() == Some(u))
    });
    let mut lines: Vec<_> = newest.by_ref().take(PAGE).map(line).collect();
    lines.reverse();
    let mut noted = events.iter().rev().filter(|r| {
        let event = r.event();
        unit.is_none() && event.kind == "project_note" && project.is_none_or(|p| event.project == p)
    });
    let notes: Vec<_> = noted.by_ref().take(PAGE).map(note).collect();
    let note_count = (notes.len() + noted.count()) as u64;
    JournalPage {
        lines,
        older: newest.next().is_some(),
        notes,
        note_count,
    }
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::Refusal;
    use kapel_link::{JournalPage, Page, Query};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn ask(core: &Core, project: Option<&str>, unit: Option<&str>, before_seq: Option<u64>) -> Result<Page, Refusal> {
        let query = Query::Journal {
            project: project.map(str::to_string),
            unit: unit.map(str::to_string),
            before_seq,
        };
        Backend::new(NoLive).page_at(core, &query, 0)
    }

    fn shown(core: &Core, project: Option<&str>, unit: Option<&str>, before: Option<u64>) -> Option<JournalPage> {
        match ask(core, project, unit, before) {
            Ok(Page::Journal(page)) => Some(page),
            _ => None,
        }
    }

    fn seqs(page: &JournalPage) -> Vec<u64> {
        page.lines.iter().map(|l| l.seq).collect()
    }

    #[test]
    fn the_journal_page_keeps_the_order_filters_and_pages() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-journal-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let who = json!({"role": "program"});
        let event = json!({"seq": 0, "kind": "project_registered", "project": "p", "who": who, "data": data});
        let first = core.record(serde_json::from_value(event)?)?.event().seq;
        let who = json!({"role": "executor", "session": "7", "env": {"value": "h 1"}, "model": {"no_data": "w"}});
        let event = json!({"seq": 0, "kind": "run_finished", "project": "q", "who": who, "unit": "U-1",
            "attempt": 2, "run": "3", "device": "d", "commit": "c", "package_version": "1",
            "outcome": "no_result", "cause": first});
        let second = core.record(serde_json::from_value(event)?)?.event().seq;
        let all = shown(&core, None, None, None).ok_or("no page")?;
        // Opening the core journals an event of its own before these two.
        let opening = core.events_after(0)[0].event().seq;
        assert_eq!((seqs(&all), all.older), (vec![opening, first, second], false));
        let full = serde_json::to_value(&all.lines[2])?;
        let expected = json!({"seq": second, "at_ms": core.events_after(0)[2].at_ms(), "kind": "run_finished",
            "project": "q", "unit": "U-1", "attempt": 2, "run": "3", "device": "d", "role": "executor",
            "session": "7", "harness": "h 1", "model": "no data", "outcome": "no result", "commit": "c",
            "package_version": "1", "cause": first, "check": null, "no_result_steps": []});
        assert_eq!(full, expected);
        assert_eq!((&all.lines[1].harness, &all.lines[1].model), (&None, &None));
        let own = shown(&core, Some("p"), None, None).ok_or("no page")?;
        assert_eq!(seqs(&own), [first]);
        let unit = shown(&core, None, Some("U-1"), None).ok_or("no page")?;
        assert_eq!(seqs(&unit), [second]);
        let neither = shown(&core, Some("p"), Some("U-1"), None).ok_or("no page")?;
        assert_eq!((seqs(&neither), neither.older), (vec![], false));
        assert!(matches!(ask(&core, Some("q"), None, None), Err(Refusal::Refused(_))));
        for _ in 0..200 {
            let event = json!({"seq": 0, "kind": "k", "project": "p", "who": {"role": "program"}});
            core.record(serde_json::from_value(event)?)?;
        }
        let numbers: Vec<u64> = core.events_after(0).iter().map(|r| r.event().seq).collect();
        let newest = shown(&core, None, None, None).ok_or("no page")?;
        assert_eq!((seqs(&newest), newest.older), (numbers[3..].to_vec(), true));
        let rest = shown(&core, None, None, Some(numbers[3])).ok_or("no page")?;
        assert_eq!((seqs(&rest), rest.older), (numbers[..3].to_vec(), false));
        let exact = shown(&core, None, None, Some(numbers[200])).ok_or("no page")?;
        assert_eq!((seqs(&exact), exact.older), (numbers[..200].to_vec(), false));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn the_notes_come_from_the_whole_journal_newest_first() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-notes-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let add = |core: &mut Core, project: &str, kind: &str, what: &str| -> R {
            let event = json!({"seq": 0, "kind": kind, "project": project, "who": {"role": "program"},
                "unit": "U-1", "data": {"file": "a.rs", "what": what}});
            core.record(serde_json::from_value(event)?)?;
            Ok(())
        };
        add(&mut core, "p", "project_note", "old")?;
        add(&mut core, "q", "project_note", "other")?;
        add(&mut core, "p", "project_note", "new")?;
        for _ in 0..200 {
            add(&mut core, "p", "k", "")?;
        }
        let whats = |page: &JournalPage| page.notes.iter().map(|n| n.what.clone()).collect::<Vec<_>>();
        let events = core.events_after(0);
        let own = super::page(events, Some("p"), None, Some(0));
        assert_eq!((whats(&own), own.note_count), (vec!["new".into(), "old".into()], 2));
        let first = &own.notes[1];
        assert_eq!((first.unit.as_deref(), first.file.as_str()), (Some("U-1"), "a.rs"));
        let unit = super::page(events, Some("p"), Some("U-1"), None);
        assert_eq!((whats(&unit), unit.note_count), (vec![], 0));
        for _ in 0..200 {
            add(&mut core, "p", "project_note", "more")?;
        }
        let full = super::page(core.events_after(0), Some("p"), None, None);
        assert_eq!((full.notes.len(), full.note_count), (200, 202));
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn a_gate_result_line_names_its_no_result_steps_and_reasons() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-noresult-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let steps = json!([{"step": "mutants", "reason": "a mutant command did not run: x"}]);
        let event = json!({"seq": 0, "kind": "gate_result", "project": "p", "who": {"role": "program"},
            "unit": "U-1", "data": {"outcome": "no_result", "no_result_steps": steps}});
        core.record(serde_json::from_value(event)?)?;
        let page = super::page(core.events_after(0), Some("p"), Some("U-1"), None);
        assert_eq!(
            page.lines[0].no_result_steps,
            ["mutants: a mutant command did not run: x"]
        );
        assert_eq!(page.lines[0].check, None);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[test]
    fn only_a_check_trigger_line_names_its_check() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-check-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        for kind in ["check_triggered", "k"] {
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": "program"},
                "data": {"check": "c"}});
            core.record(serde_json::from_value(event)?)?;
        }
        let page = super::page(core.events_after(0), Some("p"), None, None);
        let checks: Vec<_> = page.lines.iter().map(|l| l.check.as_deref()).collect();
        assert_eq!(checks, [Some("c"), None]);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
