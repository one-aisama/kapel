//! The ordered answers of a missing tool item, one list for raising, listing and answering it (R-064, R-125).

use crate::toolneed::{install_command, install_failed, nothing_to_install, off_value, tool_setting};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolAnswer {
    RetryInstall,
    InstalledByOwner,
    Install,
    CheckAgain,
    SwitchOff,
    LeaveRed,
}

impl ToolAnswer {
    pub fn label(self, tool: &str) -> String {
        match self {
            Self::RetryInstall => "Try the install again".to_owned(),
            Self::InstalledByOwner => "I installed it myself".to_owned(),
            Self::Install => "Install the tool".to_owned(),
            Self::CheckAgain => format!("I installed {tool} myself, check again"),
            Self::SwitchOff => "Switch the check off".to_owned(),
            Self::LeaveRed => "Leave the unit red".to_owned(),
        }
    }

    /// Whether the program has to act on the answer before the gate runs again.
    pub fn installs_or_checks(self) -> bool {
        matches!(self, Self::RetryInstall | Self::Install | Self::CheckAgain)
    }
}

pub fn tool_answers(tool: &str, failed: bool) -> Vec<ToolAnswer> {
    let mut answers = Vec::new();
    if !nothing_to_install(tool) {
        if failed {
            answers.extend([ToolAnswer::RetryInstall, ToolAnswer::InstalledByOwner]);
        } else if install_command(tool).is_some() {
            answers.push(ToolAnswer::Install);
        } else {
            answers.push(ToolAnswer::CheckAgain);
        }
    }
    if tool_setting(tool).is_some() {
        answers.push(ToolAnswer::SwitchOff);
    }
    answers.push(ToolAnswer::LeaveRed);
    answers
}

/// The answers as the title of the item names them.
pub fn ways_out(tool: &str, failed: bool) -> String {
    let named = tool_answers(tool, failed).into_iter().map(|answer| {
        let label = answer.label(tool);
        match tool_setting(tool).filter(|_| answer == ToolAnswer::SwitchOff) {
            Some(setting) => format!("{label} (set {setting} to {} with your reason)", off_value(setting)),
            None => label,
        }
    });
    named.collect::<Vec<_>>().join("; ")
}

/// Whether the chosen answer of the item titled `title` leaves the unit as it is.
pub fn leaves_red(tool: &str, title: &str, choice: usize) -> bool {
    tool_answers(tool, install_failed(title)).get(choice) == Some(&ToolAnswer::LeaveRed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ToolAnswer::{CheckAgain, Install, InstalledByOwner, LeaveRed, RetryInstall, SwitchOff};

    #[test]
    fn every_tool_item_has_answers_and_the_last_leaves_the_unit_red() {
        let cases = [
            ("zip", false, vec![CheckAgain, LeaveRed]),
            ("coverage", false, vec![Install, SwitchOff, LeaveRed]),
            ("pytest", false, vec![Install, LeaveRed]),
            ("bandit", false, vec![CheckAgain, SwitchOff, LeaveRed]),
            ("c8", true, vec![RetryInstall, InstalledByOwner, SwitchOff, LeaveRed]),
            ("ruff", true, vec![RetryInstall, InstalledByOwner, LeaveRed]),
            ("python-licence-data", false, vec![SwitchOff, LeaveRed]),
        ];
        for (tool, failed, answers) in cases {
            assert_eq!(tool_answers(tool, failed), answers, "{tool}");
        }
    }

    #[test]
    fn the_title_names_every_answer_with_the_setting_it_changes() {
        assert_eq!(
            ways_out("coverage", false),
            "Install the tool; Switch the check off (set mutants to none with your reason); Leave the unit red"
        );
    }

    #[test]
    fn only_the_last_answer_leaves_the_unit_red() {
        assert!(leaves_red("pytest", "t", 1));
        assert!(!leaves_red("pytest", "t", 0));
        assert!(!leaves_red("pytest", "The install failed: x", 1));
        assert!(leaves_red("pytest", "The install failed: x", 2));
    }
}
