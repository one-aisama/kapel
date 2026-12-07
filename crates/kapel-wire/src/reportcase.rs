//! The oldest report the center has not read, the task made of it and the record that it was read (R-016, R-091).

use crate::base::draft_in;
use crate::centerapply::ApplyError;
use crate::centerfacts::NO_SHELL;
use crate::centergap::{record_gaps, split_lines};
use crate::research::record_asked;
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde_json::json;

/// A `subcenter_report` or `research_report` that no `center_report_read` names yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub seq: u64,
    pub kind: String,
    pub text: String,
}

/// The oldest report of the project that is not read.
pub fn pending(events: &[Recorded], project: &str) -> Option<Report> {
    let mut unread: Vec<Report> = Vec::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        let data = event.data.as_ref();
        if event.kind == "subcenter_report" || event.kind == "research_report" {
            let text = data.map_or_else(String::new, ToString::to_string);
            unread.push(Report {
                seq: event.seq,
                kind: event.kind.clone(),
                text,
            });
        } else if event.kind == "center_report_read" {
            let named = data.and_then(|d| d.get("report")?.as_u64());
            unread.retain(|report| Some(report.seq) != named);
        }
    }
    unread.into_iter().next()
}

/// The task of a center session that reads `report`.
pub fn prompt(report: &Report) -> String {
    format!(
        "A report of kind {} came in. Read it; if it shows a gap in the rules or needs research, begin your final \
         text with lines `GAP: {{\"title\":\"..\",\"rule\":\"R-NNN\"}}` or `RESEARCH: {{\"question\":\"..\",\
         \"relies_on\":\"P-NNN or R-NNN\"}}`; in a GAP line the rule is `R-` and three digits taken from the \
         requirements (for example R-014), never a name or a word; a gap in no numbered rule is not written as a GAP; the rest of the text is not used.\n{NO_SHELL}\n{}",
        report.kind, report.text
    )
}

/// Records that `session` read `report`, with the reason it failed if it did.
pub fn record_read(core: &mut Core, project: &str, session: &str, report: &Report, failed: Option<&str>) {
    let data = json!({"report": report.seq, "session": session, "reason": failed});
    let mut event = draft_in(project, "center_report_read", Role::Center, None, data);
    event.cause = Some(report.seq);
    if let Err(e) = core.record(event) {
        eprintln!("kapel: cannot record the read of report {}: {e}", report.seq);
    }
}

/// Applies the GAP and RESEARCH lines of the final text of the session and records the report as read; a failed
/// turn or a refused line is the reason of the record.
pub fn settle(
    core: &mut Core,
    (project, plan): (&str, &PlanFile),
    session: &str,
    report: &Report,
    answer: (bool, &str),
) {
    let (is_error, text) = answer;
    let applied = if is_error {
        Err(format!("the center's turn failed: {text}"))
    } else {
        let lines = split_lines(text).map_err(|e| format!("bad line: {e}"));
        lines.and_then(|(gaps, asked, ..)| {
            let both = record_gaps(core, project, session, &gaps)
                .and_then(|()| record_asked(core, project, session, plan, &asked));
            both.map_err(|e| match e {
                ApplyError::Refused(reason) | ApplyError::Failed(reason) => reason,
            })
        })
    };
    record_read(core, project, session, report, applied.err().as_deref());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_says_how_a_gap_rule_is_written() {
        let report = Report {
            seq: 1,
            kind: "subcenter_report".to_string(),
            text: "the text".to_string(),
        };
        let text = prompt(&report);
        assert!(text.contains("`R-` and three digits"), "{text}");
        assert!(text.contains("never a name or a word"), "{text}");
        assert!(
            text.contains("a gap in no numbered rule is not written as a GAP"),
            "{text}"
        );
        assert!(text.contains(NO_SHELL), "{text}");
        assert!(text.ends_with("the text"), "{text}");
    }
}
