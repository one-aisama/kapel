//! Launch arguments of the Bash sandbox for sessions with write roots (R-057).

use std::path::PathBuf;

use kapel_device::card::Os;

/// The settings that switch the Claude Code Bash sandbox on, without an unsandboxed retry.
const SANDBOX_SETTINGS: &str = r#"{"sandbox":{"enabled":true,"failIfUnavailable":true,"allowUnsandboxedCommands":false,"autoAllowBashIfSandboxed":true}}"#;

/// What holds the Bash writes of a session inside its write roots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BashBoundary {
    /// The Claude Code Bash sandbox.
    Sandbox,
    /// The lexical Bash check: native Windows has no sandbox.
    Lexical,
}

impl BashBoundary {
    /// The boundary a device of this OS gives.
    pub fn of(os: Os) -> Self {
        match os {
            Os::Linux | Os::Macos => Self::Sandbox,
            Os::Windows => Self::Lexical,
        }
    }
}

/// The launch arguments; `None` means unrestricted writes, an empty list no added directory.
pub fn launch_args(boundary: BashBoundary, write_roots: Option<&[PathBuf]>) -> Vec<String> {
    let (BashBoundary::Sandbox, Some(roots)) = (boundary, write_roots) else {
        return Vec::new();
    };
    let mut args = vec!["--settings".to_owned(), SANDBOX_SETTINGS.to_owned()];
    args.extend(roots.iter().map(|root| format!("--add-dir={}", root.to_string_lossy())));
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn assert_settings(args: &[String]) {
        assert_eq!(args[0], "--settings");
        let settings: Value = serde_json::from_str(&args[1]).unwrap_or_default();
        let expected = json!({"sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": true,
        }});
        assert_eq!(settings, expected);
    }

    #[test]
    fn linux_and_macos_carry_the_sandbox_and_the_roots_in_order() {
        let roots = [PathBuf::from("/work/b"), PathBuf::from("/work/a")];
        for os in [Os::Linux, Os::Macos] {
            let args = launch_args(BashBoundary::of(os), Some(&roots));
            assert_eq!(args.len(), 4);
            assert_settings(&args);
            assert_eq!(args[2..], ["--add-dir=/work/b", "--add-dir=/work/a"]);
        }
    }

    #[test]
    fn windows_and_unrestricted_carry_none() {
        let roots = [PathBuf::from("/work/a")];
        assert!(launch_args(BashBoundary::of(Os::Windows), Some(&roots)).is_empty());
        for os in [Os::Linux, Os::Macos, Os::Windows] {
            assert!(launch_args(BashBoundary::of(os), None).is_empty());
        }
    }

    #[test]
    fn empty_roots_give_the_settings_without_added_directories() {
        let args = launch_args(BashBoundary::Sandbox, Some(&[]));
        assert_eq!(args.len(), 2);
        assert_settings(&args);
    }
}
