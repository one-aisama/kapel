//! What the end of an executor's turn means: hand-in, unclear view, one nudge, or give up (R-015, R-019, R-058).

use kapel_wire::unitclone::HandInRead;

/// The step that follows the end of an executor's turn.
#[derive(Debug, PartialEq)]
pub enum TurnEnd {
    /// The commit the program read from the unit folder.
    HandIn(String),
    /// The question of an executor that met an unclear view (R-019).
    Unclear(String),
    /// A message for the executor's session.
    Nudge(String),
    /// Why the unit is not handed in.
    GiveUp(String),
}

/// A hand-in is decided from the program's own read of the unit folder, never from the session's text (R-058).
/// `nudged` says that the executor was already nudged: there is only one nudge.
/// A final `text` whose first line asks an `UNCLEAR:` question ends the turn with it, whatever was read (R-019).
pub fn executor_turn(read: Result<HandInRead, String>, nudged: bool, text: &str) -> TurnEnd {
    let first = text.lines().next().and_then(|line| line.strip_prefix("UNCLEAR:"));
    if let Some(question) = first.map(str::trim).filter(|question| !question.is_empty()) {
        return TurnEnd::Unclear(question.to_string());
    }
    let problem = match read {
        Ok(HandInRead::Commit(commit)) => return TurnEnd::HandIn(commit),
        Ok(HandInRead::NoCommit) => "no new commit",
        Ok(HandInRead::Dirty) => "the working tree is not clean",
        Ok(HandInRead::WrongBranch) => "the current branch is not the unit branch",
        Err(error) => return TurnEnd::GiveUp(error),
    };
    if nudged {
        return TurnEnd::GiveUp(format!("after one nudge: {problem}"));
    }
    TurnEnd::Nudge(format!(
        "Your work is not handed in: {problem}. Commit all your work on the current branch, \
         leave the working tree clean and end your turn."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_commit_is_handed_in_nudged_or_not() {
        for nudged in [false, true] {
            let read = Ok(HandInRead::Commit("abc123".to_string()));
            assert_eq!(
                executor_turn(read, nudged, "done"),
                TurnEnd::HandIn("abc123".to_string())
            );
        }
    }

    #[test]
    fn each_problem_is_nudged_once_with_its_name_and_the_request() {
        for (read, problem) in problems() {
            let end = executor_turn(Ok(read), false, "done");
            let message = format!(
                "Your work is not handed in: {problem}. Commit all your work on the current branch, \
                 leave the working tree clean and end your turn."
            );
            assert_eq!(end, TurnEnd::Nudge(message));
        }
    }

    #[test]
    fn each_problem_after_the_nudge_gives_up_with_its_name() {
        for (read, problem) in problems() {
            let reason = format!("after one nudge: {problem}");
            assert_eq!(executor_turn(Ok(read), true, "done"), TurnEnd::GiveUp(reason));
        }
    }

    #[test]
    fn a_read_error_gives_up_with_the_error_nudged_or_not() {
        for nudged in [false, true] {
            let end = executor_turn(Err("git failed".to_string()), nudged, "");
            assert_eq!(end, TurnEnd::GiveUp("git failed".to_string()));
        }
    }

    #[test]
    fn an_unclear_first_line_is_the_question_whatever_the_read_says() {
        let reads = [
            Ok(HandInRead::Commit("abc123".to_string())),
            Ok(HandInRead::NoCommit),
            Err("git failed".to_string()),
        ];
        for read in reads {
            let end = executor_turn(read, true, "UNCLEAR: Which colour?\nRed or blue.");
            assert_eq!(end, TurnEnd::Unclear("Which colour?".to_string()));
        }
    }

    #[test]
    fn a_blank_question_is_not_unclear() {
        let end = executor_turn(
            Ok(HandInRead::Commit("abc123".to_string())),
            false,
            "UNCLEAR: \t\nWhich?",
        );
        assert_eq!(end, TurnEnd::HandIn("abc123".to_string()));
    }

    #[test]
    fn a_mention_further_down_is_not_unclear() {
        let read = Ok(HandInRead::Commit("abc123".to_string()));
        let end = executor_turn(read, false, "Done.\nUNCLEAR: Which colour?");
        assert_eq!(end, TurnEnd::HandIn("abc123".to_string()));
    }

    fn problems() -> [(HandInRead, &'static str); 3] {
        [
            (HandInRead::NoCommit, "no new commit"),
            (HandInRead::Dirty, "the working tree is not clean"),
            (HandInRead::WrongBranch, "the current branch is not the unit branch"),
        ]
    }
}
