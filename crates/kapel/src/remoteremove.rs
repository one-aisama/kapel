//! Look at and removal of the folders of a unit on an ssh device: folder, judge repository, launchers (R-005, R-015, R-077).

use std::time::Duration;

use kapel_device::{Os, SshRunError, linux_script, quote_sh, run};

use crate::remoteclone::{RemoteRepo, plain_name};

/// How long the removal on the device may take.
const LIMIT: Duration = Duration::from_secs(600);

/// What a command does with each name it finds.
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Look,
    Remove,
}

/// The sh script that prints the names of `paths` that are there, removing each first on `Act::Remove`.
fn linux_command(paths: &[String], act: Act) -> String {
    let paths: Vec<String> = paths.iter().map(|path| quote_sh(path)).collect();
    // rm removes a link as the link itself and follows none inside a folder.
    let remove = match act {
        Act::Look => "",
        Act::Remove => r#"rm -rf -- "$p" || exit 5; "#,
    };
    let each = format!(r#"if [ -e "$p" ] || [ -L "$p" ]; then {remove}printf '%s\n' "${{p##*/}}"; fi"#);
    linux_script(&format!("for p in {}; do {each}; done", paths.join(" ")))
}

/// The PowerShell command that does the same on windows with the names `unit` followed by `tail`.
fn windows_command(remote: &RemoteRepo, unit: &str, tail: &str, act: Act) -> Result<String, String> {
    let folder = format!("{}/{}", remote.device.root, remote.project);
    // cmd reads the first four inside double quotes; PowerShell takes the curly marks for its single quote.
    if folder.contains(['"', '%', '\r', '\n', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}']) {
        let id = remote.device.id.as_str();
        return Err(format!("the root folder of the device {id} cannot be quoted"));
    }
    let folder = folder.replace('\'', "''");
    // A reparse point (1024) is not entered: Delete removes the link itself. Git files are read-only (1).
    let remove = "function Remove-Tree($i) { \
         if ($i.PSIsContainer -and -not ($i.Attributes -band 1024)) { \
         foreach ($c in @(Get-ChildItem -LiteralPath $i.FullName -Force)) { Remove-Tree $c } }; \
         if ($i.Attributes -band 1) { $i.Attributes = $i.Attributes -bxor 1 }; $i.Delete() }; ";
    let (define, take) = match act {
        Act::Look => ("", ""),
        Act::Remove => (remove, "Remove-Tree $i; "),
    };
    let found = format!(
        "if (Test-Path -LiteralPath '{folder}') {{ \
         foreach ($i in @(Get-ChildItem -LiteralPath '{folder}' -Force)) {{ \
         if ($i.Name -match '^{unit}{tail}$') {{ {take}$i.Name }} }} }}"
    );
    let script = format!("$ErrorActionPreference = 'Stop'; {define}{found}");
    Ok(format!("powershell -NoProfile -Command \"{script}\""))
}

/// Refuses a project or unit name that is not plain, before anything is sent to the device.
fn checked_names(remote: &RemoteRepo, unit: &str) -> Result<(), String> {
    for name in [remote.project.as_str(), unit] {
        if !plain_name(name) {
            return Err(format!("bad project or unit name {name:?}"));
        }
    }
    Ok(())
}

/// Runs `command` on the device and gives the lines it printed; `what` names the work in a reason.
/// No reason holds what ssh or the device printed: that may name the address, the user or the key.
fn printed_names(remote: &RemoteRepo, command: &str, what: &str) -> Result<Vec<String>, String> {
    let id = remote.device.id.as_str();
    let output = run(&remote.device.target, command, b"", LIMIT).map_err(|error| {
        let why = match error {
            SshRunError::Unreachable(_) => "it is unreachable".to_string(),
            other => other.to_string(),
        };
        format!("no answer from the device {id}: {why}")
    })?;
    if output.code != 0 {
        let code = output.code;
        return Err(format!("the {what} on the device {id} failed with exit code {code}"));
    }
    let printed = String::from_utf8_lossy(&output.stdout);
    Ok(printed.lines().map(str::to_string).collect())
}

/// Removes the folders of `unit` on the device and gives the names that were there.
/// No reason holds what ssh or the device printed.
pub fn remove_remote_unit(remote: &RemoteRepo, unit: &str) -> Result<Vec<String>, String> {
    checked_names(remote, unit)?;
    let command = if remote.os == Os::Windows {
        windows_command(remote, unit, r"(\.git|\.[0-9]+\.cmd)?", Act::Remove)?
    } else {
        linux_command(&[remote.folder(unit), remote.judge(unit)], Act::Remove)
    };
    printed_names(remote, &command, "removal")
}

/// Which of the two folders of a unit are on the device; a link counts as there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemotePresence {
    pub folder: bool,
    pub judge: bool,
}

/// Looks on the device for the unit folder and the judge repository of `unit`.
/// No reason holds what ssh or the device printed.
pub fn present_remote_unit(remote: &RemoteRepo, unit: &str) -> Result<RemotePresence, String> {
    checked_names(remote, unit)?;
    let command = if remote.os == Os::Windows {
        windows_command(remote, unit, r"(\.git)?", Act::Look)?
    } else {
        linux_command(&[remote.folder(unit), remote.judge(unit)], Act::Look)
    };
    let names = printed_names(remote, &command, "look")?;
    // Windows gives the name in the case it has on the disk.
    let has = |wanted: &str| names.iter().any(|name| name.eq_ignore_ascii_case(wanted));
    Ok(RemotePresence {
        folder: has(unit),
        judge: has(&format!("{unit}.git")),
    })
}

/// Removes the unit folder of `unit`, and its judge repository only with `judge`; launcher files stay.
/// Gives the names that were there. No reason holds what ssh or the device printed.
pub fn remove_half_made(remote: &RemoteRepo, unit: &str, judge: bool) -> Result<Vec<String>, String> {
    checked_names(remote, unit)?;
    let command = if remote.os == Os::Windows {
        let tail = if judge { r"(\.git)?" } else { "" };
        windows_command(remote, unit, tail, Act::Remove)?
    } else {
        let mut paths = vec![remote.folder(unit)];
        paths.extend(judge.then(|| remote.judge(unit)));
        linux_command(&paths, Act::Remove)
    };
    printed_names(remote, &command, "removal")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn linux_removes_the_folder_and_the_judge_and_follows_no_link() -> Outcome {
        let fixture = Fixture::new("remove", LOCAL_SH);
        let mut remote = fixture.remote();
        remote.device.root = fixture.0.join("it's a $HOME root").display().to_string();
        let project = std::path::PathBuf::from(&remote.device.root).join("proj-a");
        for name in ["U-1/sub", "U-10", "outside"] {
            std::fs::create_dir_all(project.join(name))?;
        }
        std::fs::write(project.join("outside/file"), "x")?;
        std::os::unix::fs::symlink(project.join("outside"), project.join("U-1/sub/link"))?;
        std::os::unix::fs::symlink(project.join("outside"), project.join("U-1.git"))?;
        let removed = remove_remote_unit(&remote, "U-1");
        assert_eq!(removed, Ok(vec!["U-1".to_string(), "U-1.git".to_string()]));
        assert!(!project.join("U-1").exists() && project.join("U-1.git").symlink_metadata().is_err());
        assert!(project.join("outside/file").exists() && project.join("U-10").exists());
        assert_eq!(remove_remote_unit(&remote, "U-1"), Ok(Vec::new()));
        Ok(())
    }

    #[test]
    fn the_windows_command_has_literal_paths_and_an_unquotable_root_is_refused() -> Outcome {
        let seen = r#"for last; do :; done; printf '%s' "$last" > "$0.seen"; printf 'U-1\r\nU-1.3.cmd\r\n'"#;
        let fixture = Fixture::new("remove-windows", seen);
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        remote.device.root = "C:/it's".to_string();
        let removed = remove_remote_unit(&remote, "U-1");
        assert_eq!(removed, Ok(vec!["U-1".to_string(), "U-1.3.cmd".to_string()]));
        let command = std::fs::read_to_string(fixture.0.join("ssh.seen"))?;
        assert!(command.starts_with("powershell -NoProfile -Command \"$ErrorActionPreference = 'Stop'; "));
        for part in [
            "-not ($i.Attributes -band 1024)",
            "Get-ChildItem -LiteralPath 'C:/it''s/proj-a' -Force",
            r"$i.Name -match '^U-1(\.git|\.[0-9]+\.cmd)?$'",
        ] {
            assert!(command.contains(part), "{part}: {command}");
        }
        assert_eq!(command.matches('"').count(), 2);
        remote.device.root = "C:/100%".to_string();
        let refused = Err("the root folder of the device dev-a cannot be quoted".to_string());
        assert_eq!(remove_remote_unit(&remote, "U-1"), refused);
        Ok(())
    }

    #[test]
    fn an_unreachable_device_and_a_failed_command_are_errors_without_the_ssh_words() {
        for (name, script, expected) in [
            (
                "remove-lost",
                "echo \"$*\" >&2; exit 255",
                "no answer from the device dev-a: it is unreachable",
            ),
            (
                "remove-failed",
                "echo \"$*\" >&2; exit 5",
                "the removal on the device dev-a failed with exit code 5",
            ),
        ] {
            let fixture = Fixture::new(name, script);
            assert_eq!(remove_remote_unit(&fixture.remote(), "U-1"), Err(expected.to_string()));
        }
    }

    #[test]
    fn a_bad_name_is_refused_without_calling_ssh() {
        let fixture = Fixture::new("remove-name", r#": > "$0.called""#);
        let mut remote = fixture.remote();
        for bad in ["", "-x", "..", "a/b", "a b"] {
            assert!(remove_remote_unit(&remote, bad).is_err(), "{bad:?}");
        }
        remote.project = "..".to_string();
        assert!(remove_remote_unit(&remote, "U-1").is_err());
        assert!(!fixture.0.join("ssh.called").exists());
    }

    #[test]
    fn present_answers_for_none_the_folder_only_and_both() -> Outcome {
        let fixture = Fixture::new("present", LOCAL_SH);
        let remote = fixture.remote();
        let there = |folder, judge| Ok(RemotePresence { folder, judge });
        assert_eq!(present_remote_unit(&remote, "U-1"), there(false, false));
        std::fs::create_dir_all(remote.folder("U-1"))?;
        assert_eq!(present_remote_unit(&remote, "U-1"), there(true, false));
        // A link to nothing counts as existing.
        std::os::unix::fs::symlink(fixture.0.join("nowhere"), remote.judge("U-1"))?;
        assert_eq!(present_remote_unit(&remote, "U-1"), there(true, true));
        Ok(())
    }

    #[test]
    fn a_half_made_removal_takes_the_judge_only_when_asked_and_follows_no_link() -> Outcome {
        let fixture = Fixture::new("half", LOCAL_SH);
        let remote = fixture.remote();
        let outside = fixture.0.join("outside");
        for path in [
            remote.judge("U-1"),
            remote.folder("U-10"),
            outside.display().to_string(),
        ] {
            std::fs::create_dir_all(path)?;
        }
        std::fs::write(remote.folder("U-1.3.cmd"), "x")?;
        std::os::unix::fs::symlink(&outside, remote.folder("U-1"))?;
        assert_eq!(remove_half_made(&remote, "U-1", false), Ok(vec!["U-1".to_string()]));
        assert!(std::path::Path::new(&remote.folder("U-1")).symlink_metadata().is_err());
        assert!(outside.exists() && std::path::Path::new(&remote.judge("U-1")).exists());
        assert_eq!(remove_half_made(&remote, "U-1", false), Ok(Vec::new()));
        assert_eq!(remove_half_made(&remote, "U-1", true), Ok(vec!["U-1.git".to_string()]));
        assert!(!std::path::Path::new(&remote.judge("U-1")).exists());
        for kept in ["U-10", "U-1.3.cmd"] {
            assert!(std::path::Path::new(&remote.folder(kept)).exists(), "{kept}");
        }
        Ok(())
    }

    #[test]
    fn the_windows_commands_of_a_look_and_a_half_made_removal_name_only_their_folders() -> Outcome {
        let seen = r#"for last; do :; done; printf '%s' "$last" > "$0.seen"; printf 'u-1.git\r\n'"#;
        let fixture = Fixture::new("half-windows", seen);
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        remote.device.root = "C:/it's".to_string();
        let command = || std::fs::read_to_string(fixture.0.join("ssh.seen"));
        let found = RemotePresence {
            folder: false,
            judge: true,
        };
        assert_eq!(present_remote_unit(&remote, "U-1"), Ok(found));
        let look = command()?;
        assert!(look.contains(r"$i.Name -match '^U-1(\.git)?$') { $i.Name }"), "{look}");
        assert!(!look.contains("Remove-Tree") && !look.contains("Delete"), "{look}");
        for (judge, name) in [(false, "'^U-1$'"), (true, r"'^U-1(\.git)?$'")] {
            remove_half_made(&remote, "U-1", judge)?;
            let removal = command()?;
            for part in [
                "-not ($i.Attributes -band 1024)",
                "Get-ChildItem -LiteralPath 'C:/it''s/proj-a' -Force",
                &format!("$i.Name -match {name}) {{ Remove-Tree $i; $i.Name }}"),
            ] {
                assert!(removal.contains(part), "{part}: {removal}");
            }
            assert_eq!(removal.matches('"').count(), 2);
        }
        Ok(())
    }

    #[test]
    fn a_look_and_a_half_made_removal_refuse_bad_names_and_an_unreachable_device() {
        let fixture = Fixture::new("half-lost", "echo \"$*\" >&2; exit 255");
        let remote = fixture.remote();
        let lost = "no answer from the device dev-a: it is unreachable".to_string();
        assert_eq!(present_remote_unit(&remote, "U-1"), Err(lost.clone()));
        assert_eq!(remove_half_made(&remote, "U-1", true), Err(lost));
        let bad = Err("bad project or unit name \"..\"".to_string());
        assert_eq!(present_remote_unit(&remote, ".."), bad);
        assert!(remove_half_made(&remote, "..", true).is_err());
    }
}
