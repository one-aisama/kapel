//! The notice text of a red step: each failed command by name with the first informative lines of its failure (R-017).

use kapel_gate::testoutcome::parse_outcomes;

use crate::gatejob::SYSTEM_CHECK;

/// Characters the whole notice text holds.
const TOTAL: usize = 1200;
/// Characters of one line, and of the line that names a command.
const LINE: usize = 200;
const HEADER: usize = 120;
/// The first informative lines and the failure lines taken of one command.
const FIRST: usize = 3;
const FAILURES: usize = 3;
/// A line is not worth cutting shorter than this.
const SHORTEST: usize = 20;

const TRACEBACK: &str = "Traceback (most recent call last):";

const NOISE: [&str; 16] = [
    "platform ",
    "rootdir:",
    "plugins:",
    "configfile:",
    "cachedir:",
    "collecting ",
    "collected ",
    "running ",
    "Running ",
    "Compiling ",
    "Checking ",
    "Downloading ",
    "Downloaded ",
    "Collecting ",
    "Updating ",
    "Finished ",
];

/// One note of the step: the line that names the command and the output under it.
struct Failed<'a> {
    head: &'a str,
    output: Vec<&'a str>,
}

/// The text of the failed commands of `notes`; `None` when it holds no note.
pub(crate) fn notice(notes: &str) -> Option<String> {
    let failed = split(notes);
    if failed.is_empty() {
        return None;
    }
    let heads: Vec<String> = failed.iter().map(|one| cut(one.head, HEADER)).collect();
    let named: usize = heads.iter().map(|head| head.chars().count() + 1).sum();
    let share = TOTAL.saturating_sub(named) / failed.len();
    let parts = heads.into_iter().zip(&failed);
    let text = parts.flat_map(|(head, one)| std::iter::once(head).chain(lines_of(&one.output, share)));
    Some(text.collect::<Vec<_>>().join("\n"))
}

/// Whether the line tells of a failing test or of the exception that ended a program.
pub(crate) fn is_failure_line(line: &str) -> bool {
    let outcome = parse_outcomes(line).iter().any(|(_, pass)| !pass);
    let cargo = line.starts_with("test ") && line.ends_with(" ... FAILED");
    outcome || cargo || line.starts_with("FAILED ") || line.ends_with(" FAILED") || is_exception(line)
}

fn is_exception(line: &str) -> bool {
    let name = line.split(':').next().unwrap_or_default();
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
    plain
        && ["Error", "Exception", "Interrupt", "Exit"]
            .iter()
            .any(|end| name.ends_with(end))
}

fn split(notes: &str) -> Vec<Failed<'_>> {
    let mut failed: Vec<Failed<'_>> = Vec::new();
    for line in notes.lines() {
        if is_head(line) {
            failed.push(Failed {
                head: line,
                output: Vec::new(),
            });
        } else if let Some(last) = failed.last_mut() {
            last.output.push(line);
        }
    }
    failed
}

fn is_head(line: &str) -> bool {
    let ends = |rest: &str| {
        ["red", "no result"].iter().any(|word| {
            let after = rest.strip_prefix(word);
            after.is_some_and(|after| after.is_empty() || after.starts_with(';'))
        })
    };
    if line.starts_with(SYSTEM_CHECK) {
        return line
            .match_indices(": ")
            .any(|(at, mark)| ends(&line[at + mark.len()..]));
    }
    let part = line.split_once(": ");
    part.is_some_and(|(name, rest)| ["build", "linter", "tests"].contains(&name) && ends(rest))
}

fn informative(line: &str) -> bool {
    let text = line.trim();
    let passed = parse_outcomes(line).iter().any(|(_, pass)| *pass);
    let passed = passed || text.ends_with(" ... ok") || text.ends_with(" PASSED");
    let ruled = text.chars().all(|c| "=-_.*~ ".contains(c));
    let progress = text.ends_with("%]") || text.contains("test session starts");
    !ruled && !passed && !progress && !NOISE.iter().any(|start| text.starts_with(start))
}

/// The places of the lines that tell the failure: the exception of the last traceback and the failing tests.
fn told(output: &[&str]) -> Vec<usize> {
    let traceback = output.iter().rposition(|line| *line == TRACEBACK);
    let raised = traceback.and_then(|at| {
        let after = output.iter().enumerate().skip(at + 1);
        let mut unindented = after.filter(|(_, line)| !line.is_empty() && !line.starts_with(char::is_whitespace));
        unindented.next().map(|(at, _)| at)
    });
    let raised = raised.or_else(|| output.iter().rposition(|line| is_exception(line)));
    let failing = output.iter().enumerate();
    let failing = failing.filter(|(_, line)| is_failure_line(line) && !is_exception(line));
    let failing = failing.map(|(at, _)| at).take(FAILURES);
    raised.into_iter().chain(failing).collect()
}

/// The chosen lines of one command, in the order of its output, within `share` characters.
fn lines_of(output: &[&str], share: usize) -> Vec<String> {
    let framed = output.contains(&TRACEBACK);
    let frame = |line: &str| framed && (line.starts_with("  File \"") || line.starts_with("    "));
    let first = output.iter().enumerate();
    let first = first.filter(|(_, line)| informative(line) && !frame(line));
    let first = first.map(|(at, _)| at).take(FIRST);
    let mut chosen: Vec<(usize, String)> = Vec::new();
    let mut left = share;
    for at in told(output).into_iter().chain(first) {
        if left < SHORTEST || chosen.iter().any(|(taken, _)| *taken == at) {
            continue;
        }
        let line = cut(output[at], LINE.min(left - 1));
        left = left.saturating_sub(line.chars().count() + 1);
        chosen.push((at, line));
    }
    chosen.sort_by_key(|(at, _)| *at);
    chosen.into_iter().map(|(_, line)| line).collect()
}

fn cut(line: &str, chars: usize) -> String {
    line.trim_end().chars().take(chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live_notes() -> String {
        let traceback = "build: red\nrunning sdist\nTraceback (most recent call last):\n  \
                         File \"setup.py\", line 3, in <module>\n    import demo_backend\n\
                         ModuleNotFoundError: No module named 'demo_backend'";
        let ruff = "linter: red\nF401 [*] `os` imported but unused\n --> app.py:1:8\n  |\nFound 1 error.";
        let passing = |range: std::ops::Range<u32>| -> String {
            range
                .map(|n| format!("test-outcome: tests::case_{n} | pass\n"))
                .collect()
        };
        let pytest = format!(
            "tests: red\n==== test session starts ====\nplatform linux\n{}test-outcome: tests::broken | fail\n{}",
            passing(0..200),
            passing(200..400)
        );
        format!("step Skeleton refused: skeleton checks not green: a; []\n{traceback}\n{ruff}\n{pytest}")
    }

    #[test]
    fn each_failed_command_is_named_with_the_lines_that_tell_its_failure() -> Result<(), &'static str> {
        let text = notice(&live_notes()).ok_or("no notes")?;
        for wanted in [
            "build: red",
            "Traceback (most recent call last):",
            "ModuleNotFoundError: No module named 'demo_backend'",
            "linter: red",
            "F401 [*] `os` imported but unused",
            "tests: red",
            "test-outcome: tests::broken | fail",
        ] {
            assert!(text.contains(wanted), "{wanted}\n{text}");
        }
        for unwanted in ["| pass", "platform linux", "test session starts", "import demo_backend"] {
            assert!(!text.contains(unwanted), "{unwanted}\n{text}");
        }
        assert!(text.chars().count() <= TOTAL, "{text}");
        Ok(())
    }

    #[test]
    fn many_long_failures_push_no_command_out() -> Result<(), &'static str> {
        let notes: String = (0..12)
            .map(|n| format!("system check c{n}: red\n{}\n", "long words ".repeat(300)))
            .collect();
        let text = notice(&notes).ok_or("no notes")?;
        for n in 0..12 {
            assert!(
                text.contains(&format!("system check c{n}: red\nlong words")),
                "{n}\n{text}"
            );
        }
        assert!(text.chars().count() <= TOTAL, "{text}");
        Ok(())
    }

    #[test]
    fn output_without_a_note_is_left_to_the_caller() {
        assert_eq!(notice("boom\nstep: red herring"), None);
    }
}
