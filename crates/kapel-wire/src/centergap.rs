//! The GAP, RESEARCH, END_WAVE, SETTING, NOT_HELPED and VIOLATION lines of a center answer; rule gaps become plan items in the journal (R-014, R-016).

use crate::base::draft_in;
use crate::centeracts::{self, Act};
use crate::centerapply::ApplyError;
use crate::plan::record_plan_change;
use crate::research::{Research, is_requirement_id};
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_model::Role;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

const ITEM_ADDED: &str = "plan_item_added";

/// A gap in the rules that the center found, with the rule it is a gap in.
#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gap {
    pub title: String,
    pub rule: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EndWave {
    reason: String,
}

/// The leading lines of an answer: its gaps, its researches, the reason to end the wave, its acts and the rest of the text.
pub type Lines<'a> = (Vec<Gap>, Vec<Research>, Option<String>, Vec<Act>, &'a str);

const DECISION: &str = "DECISION: ";

/// Splits the leading `GAP: {..}`, `RESEARCH: {..}`, `END_WAVE: {..}`, `SETTING: {..}`, `NOT_HELPED: {..}` and `VIOLATION: {..}` lines off an answer.
/// With one decision line those lines are read wherever they stand before it, and the prose between them is skipped.
pub fn split_lines(text: &str) -> Result<Lines<'_>, String> {
    let mut decisions = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        if line.starts_with(DECISION) {
            decisions.push(at);
        }
        at += line.len();
    }
    let decision = match decisions[..] {
        [] => None,
        [at] => Some(at),
        _ => return Err("only one DECISION line is accepted".to_string()),
    };
    let (mut gaps, mut researches, mut end, mut rest) = (Vec::new(), Vec::new(), None, text);
    let mut acts = Vec::new();
    loop {
        if decision.is_some_and(|at| text.len() - rest.len() >= at) {
            return Ok((gaps, researches, end, acts, rest));
        }
        let (first, after) = rest.split_once('\n').unwrap_or((rest, ""));
        let (tag, line) = first.split_once(':').unwrap_or_default();
        match tag {
            "GAP" => gaps.push(gap(line.trim())?),
            "RESEARCH" => researches.push(research(line.trim())?),
            "END_WAVE" if end.is_some() => return Err("only one END_WAVE line is accepted".to_string()),
            "END_WAVE" => end = Some(object::<EndWave>(tag, line.trim())?.reason),
            "SETTING" => acts.push(centeracts::setting(line.trim())?),
            "NOT_HELPED" => acts.push(centeracts::not_helped(line.trim())?),
            "VIOLATION" => acts.push(centeracts::violation(line.trim())?),
            _ if decision.is_some() => {}
            _ => return Ok((gaps, researches, end, acts, rest)),
        }
        rest = after;
    }
}

/// Like [`split_lines`], for an answer that may not ask for research, the end of the wave or an act.
pub fn split_gaps(text: &str) -> Result<(Vec<Gap>, &str), String> {
    match split_lines(text)? {
        (gaps, researches, None, acts, rest) if researches.is_empty() && acts.is_empty() => Ok((gaps, rest)),
        _ => Err("a RESEARCH, END_WAVE, SETTING, NOT_HELPED or VIOLATION line is not accepted here".to_string()),
    }
}

pub(crate) fn object<T: DeserializeOwned>(tag: &str, body: &str) -> Result<T, String> {
    // serde also reads a struct from an array, so the object form is checked here.
    if !body.starts_with('{') {
        return Err(format!("a {tag} line must hold one JSON object"));
    }
    serde_json::from_str(body).map_err(|e| format!("bad {tag} JSON: {e}"))
}

fn gap(body: &str) -> Result<Gap, String> {
    let gap: Gap = object("GAP", body)?;
    if gap.title.trim().is_empty() {
        return Err("the title of a GAP line is blank".to_string());
    }
    if !is_requirement_id(&gap.rule) {
        return Err(format!("the rule of a GAP line must be R-NNN, got `{}`", gap.rule));
    }
    Ok(gap)
}

fn research(body: &str) -> Result<Research, String> {
    let research: Research = object("RESEARCH", body)?;
    if research.question.trim().is_empty() {
        return Err("the question of a RESEARCH line is blank".to_string());
    }
    Ok(research)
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
    fn research_lines_are_split_off_with_the_gap_lines() -> R {
        let example = |tag| ANSWER_FORMAT.lines().find(|l| l.starts_with(tag)).ok_or("none");
        let (gap, asked) = (example("GAP:")?, example("RESEARCH:")?);
        let text = format!("{asked}\n{gap}\n{asked}\nDECISION: rework\n{{}}");
        let (gaps, researches, _, _, rest) = split_lines(&text)?;
        assert_eq!((gaps.len(), researches.len(), rest), (1, 2, "DECISION: rework\n{}"));
        assert!(split_gaps(&text).is_err());
        for body in [
            "[\"q\",\"P\"]",
            "{\"question\":\" \",\"relies_on\":\"P\"}",
            "{\"question\":\"q\"}",
        ] {
            assert!(
                split_lines(&format!("RESEARCH: {body}\nDECISION: rework")).is_err(),
                "{body}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_second_end_wave_line_is_refused_and_so_is_one_where_only_gaps_are_read() -> R {
        let line = "END_WAVE: {\"reason\":\"done\"}\n";
        let one = format!("{line}DECISION: rework\n{{}}");
        let (_, _, end, _, rest) = split_lines(&one)?;
        assert_eq!((end.as_deref(), rest), (Some("done"), "DECISION: rework\n{}"));
        let second = split_lines(&format!("{line}{one}")).err();
        assert_eq!(second.as_deref(), Some("only one END_WAVE line is accepted"));
        let gaps_only = split_gaps(&one).err();
        assert_eq!(
            gaps_only.as_deref(),
            Some("a RESEARCH, END_WAVE, SETTING, NOT_HELPED or VIOLATION line is not accepted here")
        );
        Ok(())
    }

    #[test]
    fn prose_before_the_one_decision_line_is_skipped_and_the_lines_before_it_are_read() -> R {
        let live = "I've read the project; I'm composing one unit.\nDECISION: compose\n{\"units\": []}";
        let (_, _, _, _, rest) = split_lines(live)?;
        assert_eq!(rest, "DECISION: compose\n{\"units\": []}");
        let gap = "GAP: {\"title\":\"a\",\"rule\":\"R-014\"}";
        let end = "END_WAVE: {\"reason\":\"done\"}";
        let text = format!("Prose first.\r\n{gap}\r\n\r\nMore: prose.\n{end}\nAnd this.\nDECISION: rework\n{{}}");
        let (gaps, _, ended, _, rest) = split_lines(&text)?;
        assert_eq!((gaps, ended.as_deref()), (vec![found("a")], Some("done")));
        assert_eq!(rest, "DECISION: rework\n{}");
        let twice = split_lines("Prose.\nDECISION: rework\n{}\nDECISION: rework\n{}").err();
        assert_eq!(twice.as_deref(), Some("only one DECISION line is accepted"));
        assert_eq!(split_lines("Only prose.\n{}")?.4, "Only prose.\n{}");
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
