//! A reviewer's non-blocking findings become edit proposals of their own, never part of a unit's task (R-051).

use crate::base::draft_in;
use crate::centercutapply::cut_lineage;
use crate::inbox::{record_withdrawal, waiting_from_events};
use crate::settingslog::settings_from_events;
use kapel_core::core::{Core, CoreError};
use kapel_model::Role;
use serde_json::{Value, json};

const PROPOSED_KIND: &str = "edit_proposed";
const NOTE_KIND: &str = "project_note";
const NOTE_NOTICE: &str = "findings_noted";

/// The data of a line `FINDING: <file> | <added lines> | <what> | <check or ->`; None for any other line.
fn parse_line(line: &str) -> Option<Value> {
    let mut fields = line.strip_prefix("FINDING:")?.splitn(4, '|').map(str::trim);
    let file = fields.next().filter(|f| !f.is_empty())?;
    let lines: u32 = fields.next()?.parse().ok()?;
    let what = fields.next().filter(|f| !f.is_empty())?;
    let check = fields.next().filter(|f| !f.is_empty())?;
    let check = Some(check).filter(|c| *c != "-");
    Some(json!({"file": file, "lines": lines, "what": what, "check": check}))
}

/// Records one `edit_proposed` per finding line of the review of `commit`, once per commit of the unit, up to the
/// setting `edit_units_per_unit` over the project's whole journal, counted for an original unit together with all units
/// cut from it; the lines beyond it are `project_note` events and journal one `findings_noted` fact per original unit. The ids
/// `<unit>-F<n>` count on over the project's whole journal. For an edit unit that came from a finding (R-051), or a part cut from one, the lines
/// are `project_note` events with ids `<unit>-<n>` instead, so no edit unit or case comes from them. The caller batches this with the gate step (R-099).
#[cfg(test)]
pub(crate) fn record_findings(
    core: &mut Core,
    project: &str,
    unit: &str,
    commit: &str,
    review: &str,
) -> Result<(), CoreError> {
    record_findings_for(core, project, unit, commit, review, false)
}

/// Withdraws the project's open `edit-notes-<project>-<root>` owner items once: findings are project notes now. The
/// `findings_noted` fact of the root unit is recorded when none with that id exists.
pub fn withdraw_notes_items(core: &mut Core, project: &str) -> Result<(), CoreError> {
    let prefix = format!("edit-notes-{project}-");
    let open = waiting_from_events(core.events_after(0));
    for item in open.iter().filter(|i| i.project == project) {
        let Some(root) = item.id.strip_prefix(&prefix) else {
            continue;
        };
        record_withdrawal(core, project, &item.id, "findings are project notes now")?;
        let events = core.events_after(0).iter().map(|r| r.event());
        let mut events = events.filter(|e| e.project == project && e.kind == NOTE_NOTICE);
        if !events.any(|e| e.data.as_ref().is_some_and(|d| d["id"] == json!(item.id))) {
            let text = format!("Review findings of {root} are project notes");
            let data = json!({"id": item.id, "text": text});
            core.record(draft_in(project, NOTE_NOTICE, Role::Program, Some(root), data))?;
        }
    }
    Ok(())
}

/// As [`record_findings`]; with `to_notes` (a guard's own review) every finding line is a `project_note`, as for an edit unit.
pub(crate) fn record_findings_for(
    core: &mut Core,
    project: &str,
    unit: &str,
    commit: &str,
    review: &str,
    to_notes: bool,
) -> Result<(), CoreError> {
    withdraw_notes_items(core, project)?;
    let limit = settings_from_events(core.events_after(0), project)
        .ok()
        .and_then(|s| s.get("edit_units_per_unit"))
        .unwrap_or(3) as usize;
    let events = core.events_after(0).iter().map(|r| r.event());
    let events = events.filter(|e| e.project == project);
    let lineage = cut_lineage(core.events_after(0), project, unit);
    let root = lineage.last().copied().unwrap_or(unit).to_string();
    let in_family = |u: &str| cut_lineage(core.events_after(0), project, u).last() == Some(&root.as_str());
    let mut family = events
        .clone()
        .filter(|e| e.kind == PROPOSED_KIND && e.unit.as_deref().is_some_and(in_family))
        .count();
    let note = to_notes
        || events
            .clone()
            .any(|e| e.kind == "edit_unit_added" && e.unit.as_deref().is_some_and(|u| lineage.contains(&u)));
    let of_unit = |kind: &str| {
        events
            .clone()
            .filter(|e| e.kind == kind && e.unit.as_deref() == Some(unit))
            .collect::<Vec<_>>()
    };
    let known = |e: &&kapel_journal::Event| e.commit.as_deref() == Some(commit);
    let (proposed, notes) = (of_unit(PROPOSED_KIND), of_unit(NOTE_KIND));
    if proposed.iter().chain(&notes).any(known) {
        return Ok(());
    }
    let notice = format!("edit-notes-{project}-{root}");
    let raised = events
        .clone()
        .any(|e| e.kind == NOTE_NOTICE && e.data.as_ref().is_some_and(|d| d["id"] == json!(notice)));
    let (mut proposals, mut noted) = (proposed.len(), notes.len());
    let mut overflow = false;
    for mut data in review.lines().filter_map(parse_line) {
        let propose = !note && family < limit;
        let (kind, id) = if propose {
            family += 1;
            proposals += 1;
            (PROPOSED_KIND, format!("{unit}-F{proposals}"))
        } else {
            noted += 1;
            overflow |= !note;
            (NOTE_KIND, format!("{unit}-{noted}"))
        };
        data["id"] = json!(id);
        data["source"] = json!("review");
        data["origin_unit"] = json!(unit);
        data["origin_commit"] = json!(commit);
        let mut event = draft_in(project, kind, Role::Program, Some(unit), data);
        event.commit = Some(commit.to_string());
        core.record(event)?;
    }
    if overflow && !raised {
        let text = format!("Review findings of {root} went to the project's notes: the limit of edit units is reached");
        let data = json!({"id": notice, "text": text});
        core.record(draft_in(project, NOTE_NOTICE, Role::Program, Some(&root), data))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settingslog::change_setting;
    use crate::testdir::TestDir;
    use kapel_metrics::settings::Settings;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const REVIEW: &str = "FINDING: a.rs | 9 | fix | test\nFINDING: b.rs | 3 | tidy | -";

    fn count(core: &Core, kind: &str) -> usize {
        core.events_after(0).iter().filter(|r| r.event().kind == kind).count()
    }

    #[test]
    fn findings_of_an_original_unit_are_edit_proposals() -> R {
        let dir = TestDir::new("findings", "original")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_findings(&mut core, "web", "U-1", "abc", REVIEW)?;
        assert_eq!((count(&core, "edit_proposed"), count(&core, "project_note")), (2, 0));
        Ok(())
    }

    #[test]
    fn findings_of_an_edit_unit_are_project_notes_once_per_commit() -> R {
        let dir = TestDir::new("findings", "edit-unit")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        core.record(draft_in(
            "web",
            "edit_unit_added",
            Role::Program,
            Some("U-1-F1"),
            json!({}),
        ))?;
        record_findings(&mut core, "web", "U-1-F1", "abc", REVIEW)?;
        record_findings(&mut core, "web", "U-1-F1", "abc", REVIEW)?;
        assert_eq!((count(&core, "edit_proposed"), count(&core, "project_note")), (0, 2));
        let last = core.events_after(0).last().map(|r| r.event().clone());
        let data = last.and_then(|e| e.data).unwrap_or_default();
        assert_eq!(data["id"], "U-1-F1-2");
        assert_eq!(data["origin_commit"], "abc");
        Ok(())
    }

    #[test]
    fn findings_of_a_guard_go_to_notes_once_per_commit() -> R {
        let dir = TestDir::new("findings", "to-notes")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_findings_for(&mut core, "web", "U-1", "abc", REVIEW, true)?;
        record_findings_for(&mut core, "web", "U-1", "abc", REVIEW, true)?;
        assert_eq!((count(&core, "edit_proposed"), count(&core, "project_note")), (0, 2));
        let events = core.events_after(0).iter().map(|r| r.event());
        let notes = events.filter(|e| e.kind == "project_note");
        let ids: Vec<_> = notes.filter_map(|e| e.data.as_ref().map(|d| d["id"].clone())).collect();
        assert_eq!(ids, ["U-1-1", "U-1-2"]);
        Ok(())
    }

    #[test]
    fn findings_of_parts_cut_from_an_edit_unit_are_notes_only() -> R {
        let dir = TestDir::new("findings", "cut-parts")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let cut = |ids: [&str; 2]| json!({"outcome": "cut", "ids": ids});
        for (kind, unit, data) in [
            ("edit_unit_added", "U-1-F1", json!({})),
            ("center_decision", "U-1-F1", cut(["U-1-F1-1", "U-1-F1-2"])),
            ("center_decision", "U-1-F1-1", cut(["U-1-F1-1-1", "U-1-F1-1-2"])),
        ] {
            core.record(draft_in("web", kind, Role::Program, Some(unit), data))?;
        }
        for part in ["U-1-F1-2", "U-1-F1-1-1"] {
            record_findings(&mut core, "web", part, "abc", REVIEW)?;
        }
        let kinds = ["edit_proposed", "project_note", "findings_noted"];
        assert_eq!(kinds.map(|k| count(&core, k)), [0, 4, 0]);
        Ok(())
    }

    fn limited(core: &mut Core, value: u64) -> R {
        let mut s = Settings::default();
        change_setting(core, &mut s, "web", "edit_units_per_unit", value, "owner", "test", 1)?;
        Ok(())
    }

    #[test]
    fn findings_beyond_the_limit_are_notes_with_one_findings_noted() -> R {
        let dir = TestDir::new("findings", "limit")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        limited(&mut core, 2)?;
        let four = "FINDING: a.rs | 9 | fix | test\n".repeat(4);
        record_findings(&mut core, "web", "U-1", "abc", &four)?;
        let counts = |c: &Core| {
            (
                count(c, "edit_proposed"),
                count(c, "project_note"),
                count(c, "findings_noted"),
            )
        };
        assert_eq!(counts(&core), (2, 2, 1));
        assert_eq!(count(&core, "inbox_item_added"), 0);
        record_findings(&mut core, "web", "U-1", "def", "FINDING: a.rs | 9 | fix | test")?;
        assert_eq!(counts(&core), (2, 3, 1));
        Ok(())
    }

    #[test]
    fn parts_of_a_cut_unit_share_its_limit_and_one_noted_event() -> R {
        let dir = TestDir::new("findings", "family-limit")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let cut = json!({"outcome": "cut", "ids": ["U-1-1", "U-1-2"]});
        core.record(draft_in("web", "center_decision", Role::Program, Some("U-1"), cut))?;
        for part in ["U-1-1", "U-1-2"] {
            record_findings(&mut core, "web", part, "abc", REVIEW)?;
        }
        let kinds = ["edit_proposed", "project_note", "findings_noted"];
        assert_eq!(kinds.map(|k| count(&core, k)), [3, 1, 1]);
        // The first part goes over the limit too: still one item, named after the original unit.
        record_findings(&mut core, "web", "U-1-1", "def", REVIEW)?;
        assert_eq!(kinds.map(|k| count(&core, k)), [3, 3, 1]);
        let mut events = core.events_after(0).iter().map(|r| r.event());
        let event = events.find(|e| e.kind == "findings_noted");
        let id = event.and_then(|e| e.data.as_ref()).map(|d| d["id"].clone());
        assert_eq!(id, Some(json!("edit-notes-web-U-1")));
        assert_eq!(event.and_then(|e| e.unit.as_deref()), Some("U-1"));
        assert_eq!(count(&core, "inbox_item_added"), 0);
        Ok(())
    }

    #[test]
    fn projects_with_the_same_unit_id_have_their_own_limit_and_noted_event() -> R {
        let dir = TestDir::new("findings", "two-projects")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let four = "FINDING: a.rs | 9 | fix | test\n".repeat(4);
        record_findings(&mut core, "web", "U-1", "abc", &four)?;
        record_findings(&mut core, "app", "U-1", "abc", &four)?;
        for project in ["web", "app"] {
            let of = |kind: &str| {
                let events = core.events_after(0).iter().map(|r| r.event());
                events.filter(|e| e.project == project && e.kind == kind).count()
            };
            assert_eq!((of("edit_proposed"), of("findings_noted")), (3, 1), "{project}");
        }
        let events = core.events_after(0).iter().map(|r| r.event());
        let ids = events.filter(|e| e.kind == "findings_noted");
        let ids: Vec<_> = ids.filter_map(|e| e.data.as_ref().map(|d| d["id"].clone())).collect();
        assert_eq!(ids, ["edit-notes-web-U-1", "edit-notes-app-U-1"]);
        Ok(())
    }

    #[test]
    fn a_project_with_the_limit_one_gets_one_proposal() -> R {
        let dir = TestDir::new("findings", "limit-one")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        limited(&mut core, 1)?;
        record_findings(&mut core, "web", "U-1", "abc", REVIEW)?;
        assert_eq!((count(&core, "edit_proposed"), count(&core, "project_note")), (1, 1));
        Ok(())
    }

    fn add_item(core: &mut Core, project: &str, id: &str) -> R {
        let data = json!({"id": id, "project": project, "kind": "question"});
        core.record(draft_in(project, "inbox_item_added", Role::Program, Some("U-1"), data))?;
        Ok(())
    }

    #[test]
    fn an_open_edit_notes_item_is_withdrawn_once_with_one_findings_noted() -> R {
        let dir = TestDir::new("findings", "withdraw")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        add_item(&mut core, "web", "edit-notes-web-U-1")?;
        record_findings(&mut core, "web", "U-2", "abc", "")?;
        assert_eq!(
            (count(&core, "inbox_item_withdrawn"), count(&core, "findings_noted")),
            (1, 1)
        );
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        record_findings(&mut core, "web", "U-2", "def", "")?;
        assert_eq!(
            (count(&core, "inbox_item_withdrawn"), count(&core, "findings_noted")),
            (1, 1)
        );
        Ok(())
    }

    #[test]
    fn other_projects_and_other_id_forms_are_left_open() -> R {
        let dir = TestDir::new("findings", "withdraw-other")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        add_item(&mut core, "app", "edit-notes-app-U-1")?;
        add_item(&mut core, "web", "plan-web-U-1")?;
        record_findings(&mut core, "web", "U-2", "abc", "")?;
        assert_eq!(
            (count(&core, "inbox_item_withdrawn"), count(&core, "findings_noted")),
            (0, 0)
        );
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 2);
        Ok(())
    }
}
