//! Rule gaps in a center answer, written to the journal as plan items (R-014).

use crate::base::draft_in;
use crate::centerapply::ApplyError;
use crate::plan::record_plan_change;
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_model::Role;
use serde::Deserialize;
use serde_json::json;

const ITEM_ADDED: &str = "plan_item_added";

/// A gap in the rules that the center found, with the rule it is a gap in.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    pub title: String,
    pub rule: String,
}

/// Splits the leading `GAP: {..}` lines off an answer; gives the gaps and the rest of the text.
pub fn split_gaps(text: &str) -> Result<(Vec<Gap>, &str), String> {
    let (mut gaps, mut rest) = (Vec::new(), text);
    while let Some(tail) = rest.strip_prefix("GAP:") {
        let (line, after) = tail.split_once('\n').unwrap_or((tail, ""));
        gaps.push(gap(line.trim())?);
        rest = after;
    }
    Ok((gaps, rest))
}

fn gap(body: &str) -> Result<Gap, String> {
    // serde also reads a struct from an array, so the object form is checked here.
    if !body.starts_with('{') {
        return Err("a GAP line must hold one JSON object".to_string());
    }
    let gap: Gap = serde_json::from_str(body).map_err(|e| format!("bad GAP JSON: {e}"))?;
    if gap.title.trim().is_empty() {
        return Err("the title of a GAP line is blank".to_string());
    }
    let number = gap.rule.strip_prefix("R-").unwrap_or("");
    if number.len() != 3 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("the rule of a GAP line must be R-NNN, got `{}`", gap.rule));
    }
    Ok(gap)
}

/// Records each gap whose title is not yet a plan item of the project, with its plan change, authored by the center.
pub fn record_gaps(core: &mut Core, project: &str, session: &str, gaps: &[Gap]) -> Result<(), ApplyError> {
    core.batch(|core| {
        for gap in gaps {
            let title = gap.title.trim();
            let mut events = core.events_after(0).iter().map(Recorded::event);
            let known = events.any(|e| {
                e.kind == ITEM_ADDED && e.project == project && e.data.as_ref().is_some_and(|d| d["title"] == title)
            });
            if known {
                continue;
            }
            let id = format!("gap-{}", core.next_seq()?);
            let parent = [gap.rule.clone()];
            let data = json!({"id": id, "title": title, "parent": parent, "source": "gap"});
            let mut event = draft_in(project, ITEM_ADDED, Role::Center, None, data);
            event.who.session = Some(session.to_string());
            core.record(event)?;
            let why = format!("rule gap: {title}");
            let changed = record_plan_change(core, project, "added", &id, &parent, Role::Center, &why, &parent);
            changed.map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centeranswer::{ANSWER_FORMAT, parse_decision};
    use crate::testdir::TestDir;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn found(title: &str) -> Gap {
        Gap {
            title: title.to_string(),
            rule: "R-014".to_string(),
        }
    }

    #[test]
    fn gap_lines_are_split_off_and_a_malformed_one_is_refused() -> R {
        let line = "GAP: {\"title\":\"a\",\"rule\":\"R-014\"}\r\n";
        let text = format!("{line}{line}DECISION: rework\n{{}}");
        let (gaps, rest) = split_gaps(&text)?;
        assert_eq!((gaps, rest), (vec![found("a"), found("a")], "DECISION: rework\n{}"));
        let example = ANSWER_FORMAT.lines().find(|l| l.starts_with("GAP:")).ok_or("none")?;
        assert_eq!(split_gaps(example)?.0.len(), 1);
        assert!(parse_decision(&text).is_err());
        let bad = [
            "[\"a\",\"R-014\"]",
            "{\"title\":\"a\",\"rule\":\"R-014\",\"x\":1}",
            "{\"title\":\" \",\"rule\":\"R-014\"}",
            "{\"title\":\"a\",\"rule\":\"R-14\"}",
        ];
        for body in bad {
            assert!(split_gaps(&format!("GAP: {body}\nDECISION: rework")).is_err(), "{body}");
        }
        Ok(())
    }

    #[test]
    fn a_gap_is_added_once_by_the_center_with_its_plan_change() -> R {
        let dir = TestDir::new("centergap", "once")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let twice = [found("a"), found(" a ")];
        record_gaps(&mut core, "web", "s-1", &twice).map_err(|e| format!("{e:?}"))?;
        record_gaps(&mut core, "web", "s-2", &twice).map_err(|e| format!("{e:?}"))?;
        let events: Vec<_> = core.events_after(0).iter().skip(1).map(Recorded::event).collect();
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, [ITEM_ADDED, "plan_change"]);
        assert!(events.iter().all(|e| e.who.role == Role::Center));
        let id = format!("gap-{}", events[0].seq);
        let want = json!({"id": id, "title": "a", "parent": ["R-014"], "source": "gap"});
        assert_eq!(events[0].data, Some(want));
        assert_eq!(events[1].unit, Some(id));
        let data = events[1].data.as_ref().ok_or("no data")?;
        assert_eq!(
            (&data["why"], &data["affects"]),
            (&json!("rule gap: a"), &json!(["R-014"]))
        );
        Ok(())
    }
}
