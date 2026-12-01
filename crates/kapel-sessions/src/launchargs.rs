//! Launch arguments of the Bash sandbox for sessions with write roots (R-057).

use std::path::{Path, PathBuf};

use kapel_device::card::Os;
use serde_json::{Value, json};

use crate::folderrule::{RootInFolder, check_folder_on};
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
/// A working folder outside the write roots is denied to Bash writes; one that holds a write root
/// is refused on every OS.
pub fn launch_args(os: Os, folder: &Path, write_roots: Option<&[PathBuf]>) -> Result<Vec<String>, RootInFolder> {
    let Some(roots) = write_roots else {
        return Ok(Vec::new());
    };
    check_folder_on(os, folder, roots)?;
    if BashBoundary::of(os) == BashBoundary::Lexical {
        return Ok(Vec::new());
    }
    let denied = check_write_on(os, folder, roots).is_err().then_some(folder);
    let mut args = vec!["--settings".to_owned(), sandbox_settings(denied).to_string()];
    args.extend(roots.iter().map(|root| format!("--add-dir={}", root.to_string_lossy())));
    Ok(args)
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
                let args = launch_args(os, Path::new(folder), Some(&roots)).unwrap_or_default();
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
            let args = launch_args(os, Path::new(folder), Some(&roots)).unwrap_or_default();
            assert_settings(&args, Some(folder));
            assert_eq!(args[2..], ["--add-dir=/work/a", "--add-dir=/work/b"]);
        }
    }

    #[test]
    fn windows_and_unrestricted_carry_none() {
        let roots = [PathBuf::from("/work/a")];
        let folder = Path::new("/work/c");
        assert_eq!(launch_args(Os::Windows, folder, Some(&roots)), Ok(Vec::new()));
        for os in [Os::Linux, Os::Macos, Os::Windows] {
            assert_eq!(launch_args(os, folder, None), Ok(Vec::new()));
        }
    }

    #[test]
    fn empty_roots_deny_the_folder_without_added_directories() {
        let args = launch_args(Os::Linux, Path::new("/work/a"), Some(&[])).unwrap_or_default();
        assert_eq!(args.len(), 2);
        assert_settings(&args, Some("/work/a"));
    }

    #[test]
    fn a_root_below_the_folder_is_refused_on_every_os_with_both_paths_named() {
        let cases = [
            (Os::Linux, "/work", "/work/a"),
            (Os::Macos, "/work", "/work/a"),
            (Os::Windows, r"C:\work", r"C:\work\a"),
        ];
        for (os, folder, root) in cases {
            let got = launch_args(os, Path::new(folder), Some(&[PathBuf::from(root)]));
            let reason = format!(
                "the working folder {folder} holds the write root {root}: give the session a folder of its own"
            );
            assert_eq!(got.map_err(|e| e.to_string()), Err(reason), "{os:?}");
        }
    }
}
