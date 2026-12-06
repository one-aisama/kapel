//! A reviewer's non-blocking findings become edit proposals of their own, never part of a unit's task (R-051).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_model::Role;
use serde_json::{Value, json};

const PROPOSED_KIND: &str = "edit_proposed";
const NOTE_KIND: &str = "project_note";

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

/// Records one `edit_proposed` per finding line of the review of `commit`, once per commit of the unit. The ids
/// `<unit>-F<n>` count on over the whole journal. For an edit unit that came from a finding (R-051) the lines
/// are `project_note` events with ids `<unit>-<n>` instead, so no edit unit or case comes from them. The caller batches this with the gate step (R-099).
pub(crate) fn record_findings(
    core: &mut Core,
    project: &str,
    unit: &str,
    commit: &str,
    review: &str,
) -> Result<(), CoreError> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let note = events
        .clone()
        .any(|e| e.kind == "edit_unit_added" && e.project == project && e.unit.as_deref() == Some(unit));
    let (kind, tag) = if note { (NOTE_KIND, "") } else { (PROPOSED_KIND, "F") };
    let earlier: Vec<_> = events
        .filter(|e| e.kind == kind && e.unit.as_deref() == Some(unit))
        .collect();
    let known = |e: &&kapel_journal::Event| e.project == project && e.commit.as_deref() == Some(commit);
    if earlier.iter().any(known) {
        return Ok(());
    }
    let first = earlier.len() + 1;
    for (n, mut data) in (first..).zip(review.lines().filter_map(parse_line)) {
        data["id"] = json!(format!("{unit}-{tag}{n}"));
        data["source"] = json!("review");
        data["origin_unit"] = json!(unit);
        data["origin_commit"] = json!(commit);
        let mut event = draft_in(project, kind, Role::Program, Some(unit), data);
        event.commit = Some(commit.to_string());
        core.record(event)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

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
}
