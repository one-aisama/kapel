//! The gate counts the changed lines of a unified diff, checks size and formatting, and keeps its facts against the report (R-035, R-058, R-099).

use crate::base::draft;
use crate::reconcile::gate_facts;
use kapel_core::core::{Core, CoreError};
use kapel_gate::fixsize::{SizeFacts, SizeVerdict, size_verdict};
use kapel_gate::fmtoff::check_formatting;
use kapel_gate::readfacts::{AgentReport, ReadFacts};
use kapel_model::Role;
use serde_json::json;

/// Added and removed lines of a unified diff. The hunk header says how long a hunk is, so inside it
/// every `+` or `-` line counts unless it is blank or a `//` comment; the `--- ` / `+++ ` file
/// headers are outside hunks.
pub fn diff_lines(diff: &str) -> u32 {
    let (mut old, mut new, mut changed) = (0u32, 0u32, 0u32);
    for line in diff.lines() {
        if old == 0 && new == 0 {
            (old, new) = hunk_lengths(line).unwrap_or_default();
            continue;
        }
        match line.bytes().next() {
            Some(b'+') => {
                new = new.saturating_sub(1);
                changed = changed.saturating_add(u32::from(is_code(line)));
            }
            Some(b'-') => {
                old = old.saturating_sub(1);
                changed = changed.saturating_add(u32::from(is_code(line)));
            }
            // "\ No newline at end of file" belongs to neither side.
            Some(b'\\') => {}
            _ => {
                old = old.saturating_sub(1);
                new = new.saturating_sub(1);
            }
        }
    }
    changed
}

/// True when a `+` or `-` line of a hunk is neither blank nor a `//` comment (R-035).
fn is_code(line: &str) -> bool {
    let content = line.get(1..).unwrap_or_default().trim();
    !content.is_empty() && !content.starts_with("//")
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
pub fn check_size(
    core: &mut Core,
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
        core.record(draft(kind, Role::Program, Some(unit), data))?;
    }
    Ok(verdict)
}

/// True when the diff turns no formatting off; else records `format_off` with the offending lines.
pub fn check_format(core: &mut Core, unit: &str, diff: &str) -> Result<bool, CoreError> {
    let Err(lines) = check_formatting(diff) else {
        return Ok(true);
    };
    core.record(draft("format_off", Role::Program, Some(unit), json!({"lines": lines})))?;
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
    unit: &str,
    diff: &str,
    size: &SizeInputs,
    mut read: ReadFacts,
    report: &AgentReport,
) -> Result<DiffGate, CoreError> {
    read.size_lines = diff_lines(diff);
    let facts = gate_facts(core, unit, read, report)?;
    let SizeInputs {
        limit,
        tolerance,
        fix_round,
        ref reason,
    } = *size;
    let size = check_size(core, unit, diff, limit, tolerance, fix_round, reason)?;
    let format_ok = check_format(core, unit, diff)?;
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
    use kapel_model::RunOutcome;
    use serde_json::Value;

    type R = Result<(), CoreError>;

    const SMALL: &str = "\
diff --git a/q.sql b/q.sql
--- a/q.sql
+++ b/q.sql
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
diff --git a/new.txt b/new.txt
new file mode 100644
--- /dev/null
+++ b/new.txt
@@ -0,0 +1 @@
+hello
";

    /// A new file of `n` lines, as git prints it.
    fn added(n: u32) -> String {
        let body: String = (1..=n).map(|i| format!("+line {i}\n")).collect();
        format!("--- /dev/null\n+++ b/big.rs\n@@ -0,0 +1,{n} @@\n{body}")
    }

    /// Removes the temp folder when the test ends, also when it fails.
    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open(name: &str) -> Result<(TempDir, Core), CoreError> {
        let dir = std::env::temp_dir().join(format!("kapel-wire-diffcheck-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| CoreError::JournalFault(e.to_string()))?;
        let dir = TempDir(dir);
        let core = Core::open(&dir.0.join("journal.jsonl"))?;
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
        assert_eq!(diff_lines(SMALL), 6);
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
        assert_eq!(diff_lines(&diff.join("\n")), 3);
    }

    #[test]
    fn a_small_diff_is_within_and_records_nothing() -> R {
        let (_dir, mut core) = open("small")?;
        let verdict = check_size(&mut core, "U-1", SMALL, 150, 20, true, "fix")?;
        assert_eq!(verdict, SizeVerdict::Within);
        assert!(recorded(&core).is_empty());
        Ok(())
    }

    #[test]
    fn over_the_limit_is_red_with_one_event() -> R {
        let (_dir, mut core) = open("red")?;
        let verdict = check_size(&mut core, "U-1", &added(160), 150, 20, false, "fix")?;
        assert_eq!(verdict, SizeVerdict::Red { excess: 10 });
        let data = json!({"lines": 160, "limit": 150, "excess": 10});
        assert_eq!(recorded(&core), one("size_excess", data));
        Ok(())
    }

    #[test]
    fn a_fix_round_within_tolerance_records_one_event_with_the_reason() -> R {
        let (_dir, mut core) = open("tolerance")?;
        let verdict = check_size(&mut core, "U-1", &added(160), 150, 20, true, "review fix")?;
        assert_eq!(verdict, SizeVerdict::WithinTolerance { excess: 10 });
        let data = json!({"excess": 10, "reason": "review fix"});
        assert_eq!(recorded(&core), one("size_tolerance", data));
        Ok(())
    }

    #[test]
    fn a_fix_round_within_tolerance_without_a_reason_is_red_with_one_event() -> R {
        let (_dir, mut core) = open("tolerance-blank")?;
        let verdict = check_size(&mut core, "U-1", &added(160), 150, 20, true, "   ")?;
        assert_eq!(verdict, SizeVerdict::Red { excess: 10 });
        let data = json!({"lines": 160, "limit": 150, "excess": 10});
        assert_eq!(recorded(&core), one("size_excess", data));
        Ok(())
    }

    #[test]
    fn a_clean_diff_keeps_formatting_on_and_records_nothing() -> R {
        let (_dir, mut core) = open("format-clean")?;
        assert!(check_format(&mut core, "U-1", SMALL)?);
        assert!(recorded(&core).is_empty());
        Ok(())
    }

    #[test]
    fn an_added_skip_attribute_is_refused_with_one_event() -> R {
        let (_dir, mut core) = open("format-off")?;
        // Joined at run time so this file's own diff does not contain the marker.
        let line = format!("+#[{}::skip]", "rustfmt");
        let diff = format!("--- a/x.rs\n+++ b/x.rs\n@@ -1 +1,2 @@\n{line}\n fn a() {{}}\n");
        assert!(!check_format(&mut core, "U-1", &diff)?);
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
        gate_diff(core, "U-1", diff, &size, read, &report)
    }

    #[test]
    fn a_clean_diff_with_an_honest_report_is_not_red_and_records_nothing() -> R {
        let (_dir, mut core) = open("gate-clean")?;
        let found = gate(&mut core, SMALL, 6, false)?;
        assert_eq!((found.facts.size_lines, found.size), (6, SizeVerdict::Within));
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
