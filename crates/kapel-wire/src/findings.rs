//! A reviewer's non-blocking findings become edit proposals of their own, never part of a unit's task (R-051).

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_model::Role;
use serde_json::{Value, json};

const PROPOSED_KIND: &str = "edit_proposed";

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
/// `<unit>-F<n>` count on over the whole journal. The caller batches this with the gate step (R-099).
pub(crate) fn record_findings(
    core: &mut Core,
    project: &str,
    unit: &str,
    commit: &str,
    review: &str,
) -> Result<(), CoreError> {
    let events = core.events_after(0).iter().map(|r| r.event());
    let earlier: Vec<_> = events
        .filter(|e| e.kind == PROPOSED_KIND && e.unit.as_deref() == Some(unit))
        .collect();
    let known = |e: &&kapel_journal::Event| e.project == project && e.commit.as_deref() == Some(commit);
    if earlier.iter().any(known) {
        return Ok(());
    }
    let first = earlier.len() + 1;
    for (n, mut data) in (first..).zip(review.lines().filter_map(parse_line)) {
        data["id"] = json!(format!("{unit}-F{n}"));
        data["source"] = json!("review");
        data["origin_unit"] = json!(unit);
        data["origin_commit"] = json!(commit);
        let mut event = draft_in(project, PROPOSED_KIND, Role::Program, Some(unit), data);
        event.commit = Some(commit.to_string());
        core.record(event)?;
    }
    Ok(())
}
