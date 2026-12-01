//! Launch arguments of the Bash sandbox for sessions with write roots (R-057).

use std::path::{Path, PathBuf};

use kapel_device::card::Os;
use serde_json::{Value, json};

use crate::writeguard::check_write_on;

/// What holds the Bash writes of a session inside its write roots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BashBoundary {
    /// The Claude Code Bash sandbox.
    Sandbox,
    /// The lexical Bash check: native Windows has no sandbox.
    Lexical,
}

impl BashBoundary {
    /// The boundary a device of this OS gives.
    pub(crate) fn of(os: Os) -> Self {
        match os {
            Os::Linux | Os::Macos => Self::Sandbox,
            Os::Windows => Self::Lexical,
        }
    }
}

/// The settings that switch the Claude Code Bash sandbox on, without an unsandboxed retry; every
/// Bash call still reaches Kapel as a permission request. `denied` is a folder Bash may not write.
fn sandbox_settings(denied: Option<&Path>) -> Value {
    let mut settings = json!({"sandbox": {
        "enabled": true,
        "failIfUnavailable": true,
        "allowUnsandboxedCommands": false,
        "autoAllowBashIfSandboxed": false,
    }});
    if let Some(folder) = denied {
        settings["sandbox"]["filesystem"] = json!({"denyWrite": [folder.to_string_lossy()]});
    }
    settings
}

/// The launch arguments; `None` means unrestricted writes, an empty list no added directory.
/// A working folder outside the write roots is denied to Bash writes.
pub fn launch_args(os: Os, folder: &Path, write_roots: Option<&[PathBuf]>) -> Vec<String> {
    let (BashBoundary::Sandbox, Some(roots)) = (BashBoundary::of(os), write_roots) else {
        return Vec::new();
    };
    let denied = check_write_on(os, folder, roots).is_err().then_some(folder);
    let mut args = vec!["--settings".to_owned(), sandbox_settings(denied).to_string()];
    args.extend(roots.iter().map(|root| format!("--add-dir={}", root.to_string_lossy())));
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_settings(args: &[String], denied: Option<&str>) {
        assert_eq!(args[0], "--settings");
        let settings: Value = serde_json::from_str(&args[1]).unwrap_or_default();
        let mut expected = json!({"sandbox": {
            "enabled": true,
            "failIfUnavailable": true,
            "allowUnsandboxedCommands": false,
            "autoAllowBashIfSandboxed": false,
        }});
        if let Some(folder) = denied {
            expected["sandbox"]["filesystem"] = json!({"denyWrite": [folder]});
        }
        assert_eq!(settings, expected);
    }

    #[test]
    fn a_folder_that_is_the_root_has_no_filesystem_key_and_the_roots_come_in_order() {
        let roots = [PathBuf::from("/work/b"), PathBuf::from("/work/a")];
        for os in [Os::Linux, Os::Macos] {
            for folder in ["/work/a", "/work/b/inner"] {
                let args = launch_args(os, Path::new(folder), Some(&roots));
                assert_eq!(args.len(), 4);
                assert_settings(&args, None);
                assert_eq!(args[2..], ["--add-dir=/work/b", "--add-dir=/work/a"]);
            }
        }
    }

    #[test]
    fn a_folder_outside_the_roots_is_denied_and_the_roots_are_still_added() {
        let roots = [PathBuf::from("/work/a"), PathBuf::from("/work/b")];
        let folder = r#"/work/"quoted"\folder"#;
        for os in [Os::Linux, Os::Macos] {
            let args = launch_args(os, Path::new(folder), Some(&roots));
            assert_settings(&args, Some(folder));
            assert_eq!(args[2..], ["--add-dir=/work/a", "--add-dir=/work/b"]);
        }
    }

    #[test]
    fn windows_and_unrestricted_carry_none() {
        let roots = [PathBuf::from("/work/a")];
        let folder = Path::new("/work/c");
        assert!(launch_args(Os::Windows, folder, Some(&roots)).is_empty());
        for os in [Os::Linux, Os::Macos, Os::Windows] {
            assert!(launch_args(os, folder, None).is_empty());
        }
    }

    #[test]
    fn empty_roots_deny_the_folder_without_added_directories() {
        let args = launch_args(Os::Linux, Path::new("/work/a"), Some(&[]));
        assert_eq!(args.len(), 2);
        assert_settings(&args, Some("/work/a"));
    }
}
