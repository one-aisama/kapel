//! What the end of an executor's turn means: hand-in, one nudge, or give up (R-015, R-058).

use kapel_wire::unitclone::HandInRead;

/// The step that follows the end of an executor's turn.
#[derive(Debug, PartialEq)]
pub enum TurnEnd {
    /// The commit the program read from the unit folder.
    HandIn(String),
    /// A message for the executor's session.
    Nudge(String),
    /// Why the unit is not handed in.
    GiveUp(String),
}

/// Decides from the program's own read of the unit folder, never from the session's text (R-058).
/// `nudged` says that the executor was already nudged: there is only one nudge.
pub fn executor_turn(read: Result<HandInRead, String>, nudged: bool) -> TurnEnd {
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
            assert_eq!(executor_turn(read, nudged), TurnEnd::HandIn("abc123".to_string()));
        }
    }

    #[test]
    fn each_problem_is_nudged_once_with_its_name_and_the_request() {
        for (read, problem) in problems() {
            let end = executor_turn(Ok(read), false);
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
            assert_eq!(executor_turn(Ok(read), true), TurnEnd::GiveUp(reason));
        }
    }

    #[test]
    fn a_read_error_gives_up_with_the_error_nudged_or_not() {
        for nudged in [false, true] {
            let end = executor_turn(Err("git failed".to_string()), nudged);
            assert_eq!(end, TurnEnd::GiveUp("git failed".to_string()));
        }
    }

    fn problems() -> [(HandInRead, &'static str); 3] {
        [
            (HandInRead::NoCommit, "no new commit"),
            (HandInRead::Dirty, "the working tree is not clean"),
            (HandInRead::WrongBranch, "the current branch is not the unit branch"),
        ]
    }
}
