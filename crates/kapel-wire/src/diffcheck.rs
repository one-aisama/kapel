//! The gate counts the added code lines of a unified diff, checks size and formatting, and keeps its facts against the report (R-035, R-058, R-099).

use crate::base::draft_in;
use crate::linecount::{Lang, LineCounter, lang_of};
use crate::reconcile::gate_facts;
use kapel_core::core::{Core, CoreError};
use kapel_gate::fixsize::{SizeFacts, SizeVerdict, size_verdict};
use kapel_gate::fmtoff::check_formatting;
use kapel_gate::readfacts::{AgentReport, ReadFacts};
use kapel_model::Role;
use serde_json::json;

/// Added lines of code in the code and test files of a unified diff (R-035): removed lines do not
/// count, nor do blank and comment-only lines by the file's language. The hunk header says how long
/// a hunk is, so a `+++ ` file header, which names the file, is read only outside hunks.
pub fn diff_lines(diff: &str) -> u32 {
    let (mut old, mut new, mut added) = (0u32, 0u32, 0u32);
    let (mut lang, mut counter) = (None, None);
    for line in diff.lines() {
        if old == 0 && new == 0 {
            if let Some(header) = line.strip_prefix("+++ ") {
                lang = header_lang(header);
            }
            (old, new) = hunk_lengths(line).unwrap_or_default();
            counter = lang.map(LineCounter::new);
            continue;
        }
        match line.bytes().next() {
            Some(b'-') => old = old.saturating_sub(1),
            // "\ No newline at end of file" belongs to neither side.
            Some(b'\\') => {}
            marker => {
                new = new.saturating_sub(1);
                let is_added = marker == Some(b'+');
                if !is_added {
                    old = old.saturating_sub(1);
                }
                // Context lines are fed too: they may open or close a block comment.
                let text = line.get(1..).unwrap_or_default();
                let is_code = counter.as_mut().is_some_and(|c| c.counts(text));
                added = added.saturating_add(u32::from(is_added && is_code));
            }
        }
    }
    added
}

/// The language of the file a `+++ ` header names; `/dev/null` has none.
fn header_lang(header: &str) -> Option<Lang> {
    let path = header.split_once('\t').map_or(header, |(path, _)| path);
    // git quotes a name with unusual bytes (core.quotePath); the extension needs no unescaping.
    let path = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')).unwrap_or(path);
    lang_of(path.strip_prefix("b/").unwrap_or(path))
}

/// Old and new line counts of an `@@ -a,b +c,d @@` header; an omitted count is 1.
fn hunk_lengths(line: &str) -> Option<(u32, u32)> {
    let (old, rest) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let length = |range: &str| range.split_once(',').map_or(Some(1), |(_, n)| n.parse().ok());
    Some((length(old)?, length(new)?))
}

/// Judges the size of the unit's diff: `Red` records `size_excess`, a tolerated excess with a
/// reason records `size_tolerance`, `Within` records nothing. A tolerated excess with a blank
/// reason is `Red`.
#[allow(
    clippy::too_many_arguments,
    reason = "the project, the unit and the size inputs are separate facts"
)]
pub fn check_size(
    core: &mut Core,
    project: &str,
    unit: &str,
    diff: &str,
    limit: u32,
    tolerance: u32,
    fix_round: bool,
    reason: &str,
) -> Result<SizeVerdict, CoreError> {
    let lines = diff_lines(diff);
    let verdict = size_verdict(&SizeFacts {
        lines,
        limit,
        tolerance,
        fix_round_after_failed_review: fix_round,
    });
    let verdict = match verdict {
        SizeVerdict::WithinTolerance { excess } if reason.trim().is_empty() => SizeVerdict::Red { excess },
        other => other,
    };
    let entry = match verdict {
        SizeVerdict::Red { excess } => Some(("size_excess", json!({"lines": lines, "limit": limit, "excess": excess}))),
        _ => verdict
            .record(reason)
            .map(|r| ("size_tolerance", json!({"excess": r.excess, "reason": r.reason}))),
    };
    if let Some((kind, data)) = entry {
        core.record(draft_in(project, kind, Role::Program, Some(unit), data))?;
    }
    Ok(verdict)
}

/// True when the diff turns no formatting off; else records `format_off` with the offending lines.
pub fn check_format(core: &mut Core, project: &str, unit: &str, diff: &str) -> Result<bool, CoreError> {
    let Err(lines) = check_formatting(diff) else {
        return Ok(true);
    };
    let data = json!({"lines": lines});
    core.record(draft_in(project, "format_off", Role::Program, Some(unit), data))?;
    Ok(false)
}

/// What the size of a unit's diff is judged against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeInputs {
    pub limit: u32,
    pub tolerance: u32,
    pub fix_round: bool,
    pub reason: String,
}

/// What the gate found on one diff; `red` when the size is `Red` or formatting is turned off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffGate {
    pub facts: ReadFacts,
    pub size: SizeVerdict,
    pub format_ok: bool,
    pub red: bool,
}

/// Runs the fact reconcile, the size check and the format check on the same diff. The program
/// counts the size itself: `read.size_lines` is replaced before the report is compared with it.
pub fn gate_diff(
    core: &mut Core,
    project: &str,
    unit: &str,
    diff: &str,
    size: &SizeInputs,
    mut read: ReadFacts,
    report: &AgentReport,
) -> Result<DiffGate, CoreError> {
    read.size_lines = diff_lines(diff);
    let facts = gate_facts(core, project, unit, read, report)?;
    let SizeInputs {
        limit,
        tolerance,
        fix_round,
        ref reason,
    } = *size;
    let size = check_size(core, project, unit, diff, limit, tolerance, fix_round, reason)?;
    let format_ok = check_format(core, project, unit, diff)?;
    let red = matches!(size, SizeVerdict::Red { .. }) || !format_ok;
    Ok(DiffGate {
        facts,
        size,
        format_ok,
        red,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_model::RunOutcome;
    use serde_json::Value;

    type R = Result<(), CoreError>;

    const PROJECT: &str = "acme";

    const SMALL: &str = "\
diff --git a/q.rs b/q.rs
--- a/q.rs
+++ b/q.rs
@@ -1,3 +1,3 @@
 select 1;
--- old comment
+++ counter;
 select 2;
@@ -9 +9,2 @@
-last
\\ No newline at end of file
+last
+more
diff --git a/new.rs b/new.rs
new file mode 100644
--- /dev/null
+++ b/new.rs
@@ -0,0 +1 @@
+hello
";

    /// A new file of `n` lines, as git prints it.
    fn added(n: u32) -> String {
        let body: String = (1..=n).map(|i| format!("+line {i}\n")).collect();
        format!("--- /dev/null\n+++ b/big.rs\n@@ -0,0 +1,{n} @@\n{body}")
    }

    fn open(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("diffcheck", name).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    /// Kind, unit and data of every event after `core_started`.
    fn recorded(core: &Core) -> Vec<(String, Option<String>, Option<Value>)> {
        core.events_after(1)
            .iter()
            .map(|r| r.event())
            .map(|e| (e.kind.clone(), e.unit.clone(), e.data.clone()))
            .collect()
    }

    fn one(kind: &str, data: Value) -> Vec<(String, Option<String>, Option<Value>)> {
        vec![(kind.into(), Some("U-1".into()), Some(data))]
    }

    #[test]
    fn headers_are_not_counted_but_look_alikes_inside_hunks_are() {
        assert_eq!(diff_lines(SMALL), 4);
        assert_eq!(diff_lines("--- a/x\n+++ b/x\n"), 0);
    }

    #[test]
    fn blank_and_comment_lines_are_not_counted_but_still_fill_the_hunk() {
        // The second file's headers would be counted if a skipped line did not consume the hunk.
        let diff = [
            "--- a/x.rs",
            "+++ b/x.rs",
            "@@ -1,7 +1,7 @@",
            " fn a() {",
            "-",
            "-    ",
            "-// gone",
            "-    // gone, indented",
            "-    old();",
            "+",
            "+\t",
            "+// new",
            "+    /// new, indented",
            "+    new(); // trailing comment",
            " }",
            "--- a/y.rs",
            "+++ b/y.rs",
            "@@ -0,0 +1 @@",
            "+fn b() {}",
        ];
        assert_eq!(diff_lines(&diff.join("\n")), 2);
    }

    #[test]
    fn removed_lines_are_not_counted() {
        let diff = "--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +0,0 @@\n-fn a() {}\n-fn b() {}\n";
        assert_eq!(diff_lines(diff), 0);
    }

    #[test]
    fn a_file_that_is_neither_code_nor_test_counts_nothing() {
        let diff = "--- a/x.md\n+++ b/x.md\n@@ -0,0 +1 @@\n+Some text\n";
        assert_eq!(diff_lines(diff), 0);
    }

    #[test]
    fn a_quoted_header_names_the_language() {
        let diff = |name: &str| format!("--- /dev/null\n+++ \"b/{name}\"\n@@ -0,0 +1,2 @@\n+// note\n+fn a() {{}}\n");
        assert_eq!(diff_lines(&diff(r"caf\303\251.rs")), 1);
        assert_eq!(diff_lines(&diff(r"caf\303\251.md")), 0);
    }

    #[test]
    fn a_hunk_before_any_file_header_counts_nothing() {
        assert_eq!(diff_lines("@@ -0,0 +1 @@\n+fn a() {}\n"), 0);
    }

    #[test]
    fn a_python_file_skips_hash_lines() {
        // The tab and what follows it are not part of the file name.
        let diff = "--- a/x.py\n+++ b/x.py\t2026-01-01\n@@ -0,0 +1,3 @@\n+# note\n+    # more\n+x = 1\n";
        assert_eq!(diff_lines(diff), 1);
    }

    #[test]
    fn a_context_line_opening_a_block_comment_hides_the_added_line() {
        let diff = "--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,3 @@\n /* a\n+hidden();\n  */\n";
        assert_eq!(diff_lines(diff), 0);
    }

    #[test]
    fn a_rename_or_a_deletion_counts_nothing() {
        let rename = "diff --git a/a.rs b/b.rs\nrename from a.rs\nrename to b.rs\n";
        assert_eq!(diff_lines(rename), 0);
        let deletion = "--- a/x.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-fn a() {}\n";
        assert_eq!(diff_lines(deletion), 0);
    }

    #[test]
    fn a_small_diff_is_within_and_records_nothing() -> R {
        let (_dir, mut core) = open("small")?;
        let verdict = check_size(&mut core, PROJECT, "U-1", SMALL, 150, 20, true, "fix")?;
        assert_eq!(verdict, SizeVerdict::Within);
        assert!(recorded(&core).is_empty());
        Ok(())
    }

    #[test]
    fn over_the_limit_is_red_with_one_event() -> R {
        let (_dir, mut core) = open("red")?;
        let verdict = check_size(&mut core, PROJECT, "U-1", &added(160), 150, 20, false, "fix")?;
        assert_eq!(verdict, SizeVerdict::Red { excess: 10 });
        let data = json!({"lines": 160, "limit": 150, "excess": 10});
        assert_eq!(recorded(&core), one("size_excess", data));
        Ok(())
    }

    #[test]
    fn a_fix_round_within_tolerance_records_one_event_with_the_reason() -> R {
        let (_dir, mut core) = open("tolerance")?;
        let verdict = check_size(&mut core, PROJECT, "U-1", &added(160), 150, 20, true, "review fix")?;
        assert_eq!(verdict, SizeVerdict::WithinTolerance { excess: 10 });
        let data = json!({"excess": 10, "reason": "review fix"});
        assert_eq!(recorded(&core), one("size_tolerance", data));
        Ok(())
    }

    #[test]
    fn a_fix_round_within_tolerance_without_a_reason_is_red_with_one_event() -> R {
        let (_dir, mut core) = open("tolerance-blank")?;
        let verdict = check_size(&mut core, PROJECT, "U-1", &added(160), 150, 20, true, "   ")?;
        assert_eq!(verdict, SizeVerdict::Red { excess: 10 });
        let data = json!({"lines": 160, "limit": 150, "excess": 10});
        assert_eq!(recorded(&core), one("size_excess", data));
        Ok(())
    }

    #[test]
    fn a_clean_diff_keeps_formatting_on_and_records_nothing() -> R {
        let (_dir, mut core) = open("format-clean")?;
        assert!(check_format(&mut core, PROJECT, "U-1", SMALL)?);
        assert!(recorded(&core).is_empty());
        Ok(())
    }

    #[test]
    fn an_added_skip_attribute_is_refused_with_one_event() -> R {
        let (_dir, mut core) = open("format-off")?;
        // Joined at run time so this file's own diff does not contain the marker.
        let line = format!("+#[{}::skip]", "rustfmt");
        let diff = format!("--- a/x.rs\n+++ b/x.rs\n@@ -1 +1,2 @@\n{line}\n fn a() {{}}\n");
        assert!(!check_format(&mut core, PROJECT, "U-1", &diff)?);
        assert_eq!(recorded(&core), one("format_off", json!({"lines": [line]})));
        Ok(())
    }

    /// Runs the whole diff gate with a stale size in the facts; the agent reports `reported` lines.
    fn gate(core: &mut Core, diff: &str, reported: u32, fix_round: bool) -> Result<DiffGate, CoreError> {
        let size = SizeInputs {
            limit: 150,
            tolerance: 20,
            fix_round,
            reason: " ".to_string(),
        };
        let read = ReadFacts {
            commit: "abc123".to_string(),
            size_lines: 0,
            outcome: RunOutcome::Green,
        };
        let report = AgentReport {
            commit: Some("abc123".to_string()),
            size_lines: Some(reported),
            outcome: Some(RunOutcome::Green),
        };
        gate_diff(core, PROJECT, "U-1", diff, &size, read, &report)
    }

    #[test]
    fn a_clean_diff_with_an_honest_report_is_not_red_and_records_nothing() -> R {
        let (_dir, mut core) = open("gate-clean")?;
        let found = gate(&mut core, SMALL, 4, false)?;
        assert_eq!((found.facts.size_lines, found.size), (4, SizeVerdict::Within));
        assert!(found.format_ok && !found.red);
        assert!(recorded(&core).is_empty());
        Ok(())
    }

    #[test]
    fn an_understated_size_records_the_mismatch_and_the_excess_and_is_red() -> R {
        let (_dir, mut core) = open("gate-size")?;
        let found = gate(&mut core, &added(160), 10, false)?;
        assert_eq!(found.facts.size_lines, 160);
        assert_eq!(found.size, SizeVerdict::Red { excess: 10 });
        assert!(found.format_ok && found.red);
        let mismatch = json!({"field": "size_lines", "read": "160", "reported": "10"});
        let excess = json!({"lines": 160, "limit": 150, "excess": 10});
        let expected = [one("report_mismatch", mismatch), one("size_excess", excess)].concat();
        assert_eq!(recorded(&core), expected);
        assert!(core.events_after(1).iter().all(|r| r.event().project == PROJECT));
        Ok(())
    }

    #[test]
    fn a_formatting_off_diff_is_red() -> R {
        let (_dir, mut core) = open("gate-format")?;
        let line = format!("+#[{}::skip]", "rustfmt");
        let diff = format!("--- a/x.rs\n+++ b/x.rs\n@@ -1 +1,2 @@\n{line}\n fn a() {{}}\n");
        let found = gate(&mut core, &diff, 1, false)?;
        assert_eq!(found.size, SizeVerdict::Within);
        assert!(!found.format_ok && found.red);
        assert_eq!(recorded(&core), one("format_off", json!({"lines": [line]})));
        Ok(())
    }

    #[test]
    fn a_fix_round_without_a_reason_makes_the_gate_red() -> R {
        let (_dir, mut core) = open("gate-blank-reason")?;
        let found = gate(&mut core, &added(160), 160, true)?;
        assert_eq!(found.size, SizeVerdict::Red { excess: 10 });
        assert!(found.format_ok && found.red);
        let data = json!({"lines": 160, "limit": 150, "excess": 10});
        assert_eq!(recorded(&core), one("size_excess", data));
        Ok(())
    }
}
