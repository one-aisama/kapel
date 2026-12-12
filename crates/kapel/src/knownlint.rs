//! Judges a red linter by the findings it adds to the known ones (R-112).

use std::io;
use std::path::Path;

use kapel_gate::knownfindings::KnownFindings;
use kapel_gate::lintoutput::{self, LintFinding};

use crate::remoteclone::core_git;
use crate::stepoutput::{judged_tail, tail};

/// The check the findings of the linter are recorded under.
pub(crate) const LINT_CHECK: &str = "lint";

const WHOLE: u64 = 16 * 1024 * 1024;

/// Whether the step `step` that runs `run` is the linter, whose known command is `command`.
pub(crate) fn is_linter(step: &str, run: &str, command: Option<&str>) -> bool {
    let named = matches!(step, "lint" | "linter") || step.starts_with("lint ") || step.starts_with("lint-");
    let run = run.trim_end();
    let runs = command.map(str::trim).filter(|command| !command.is_empty());
    let runs = runs.is_some_and(|command| run == command || run.ends_with(&format!("\n{command}")));
    named || (runs && !step.starts_with(crate::gatejob::SYSTEM_CHECK))
}

/// The output kept at `path` and whether it is cut: whole up to the limit, else its judged end.
pub(crate) fn whole_output(path: &Path) -> (String, bool) {
    match tail(path, WHOLE + 1) {
        Ok(text) if !too_long(&text) => (text, false),
        _ => (judged_tail(path).unwrap_or_default(), true),
    }
}

/// The output of a part of the Skeleton step; the linter's is kept whole, one byte over the limit
/// when it is cut.
pub(crate) fn skeleton_log(part: &str, path: &Path) -> io::Result<String> {
    if part == "linter" {
        tail(path, WHOLE + 1)
    } else {
        judged_tail(path)
    }
}

fn too_long(text: &str) -> bool {
    u64::try_from(text.len()).is_ok_and(|length| length > WHOLE)
}

/// The findings of the linter output read at the commit `tip`; `None` when it is cut or cannot be judged.
pub(crate) fn known_of_linter(repo: &Path, tip: &str, output: &str) -> Option<KnownFindings> {
    if too_long(output) {
        return None;
    }
    let listed = core_git(repo, &["ls-tree", "-r", "-z", "--name-only", tip]).ok()?;
    let listed = String::from_utf8_lossy(&listed);
    let tracked: Vec<String> = listed.split_terminator('\0').map(str::to_owned).collect();
    let found = lintoutput::read(output, &tracked)?;
    Some(KnownFindings::from_lint(LINT_CHECK, &found))
}

/// Whether the red linter step `step` adds nothing to the known findings, and the note; `None` when
/// none are known or the output cannot be judged.
pub(crate) fn judge(
    known: &KnownFindings,
    step: &str,
    tracked: &[String],
    output: &str,
) -> Option<(bool, &'static str, String)> {
    if !known.covers(LINT_CHECK) {
        return None;
    }
    let found = lintoutput::read(output, tracked)?;
    let new = known.beyond(LINT_CHECK, &found);
    if new.is_empty() {
        return Some((true, "known red", format!("step {step}: only known findings")));
    }
    let new: Vec<String> = new.into_iter().map(line_of).collect();
    let note = format!("step {step}: new findings: {}", new.join(", "));
    Some((false, "known red", note))
}

fn line_of(finding: &LintFinding) -> String {
    let LintFinding {
        path,
        line,
        rule,
        message,
    } = finding;
    if message.contains(rule.as_str()) {
        format!("{path}:{line} {message}")
    } else {
        format!("{path}:{line} {rule} {message}")
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests;
