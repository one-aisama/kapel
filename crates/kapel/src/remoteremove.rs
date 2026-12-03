//! Removal of the folders of a unit on an ssh device: its folder, judge repository and launchers (R-005, R-015, R-077).

use std::time::Duration;

use kapel_device::{Os, SshRunError, linux_script, quote_sh, run};

use crate::remoteclone::{RemoteRepo, plain_name};

/// How long the removal on the device may take.
const LIMIT: Duration = Duration::from_secs(600);

/// The sh script that removes the folder and the judge of `unit` and prints the names that were there.
fn linux_removal(remote: &RemoteRepo, unit: &str) -> String {
    let paths = [remote.folder(unit), remote.judge(unit)].map(|path| quote_sh(&path));
    // rm removes a link as the link itself and follows none inside a folder.
    let each = r#"if [ -e "$p" ] || [ -L "$p" ]; then rm -rf -- "$p" || exit 5; printf '%s\n' "${p##*/}"; fi"#;
    linux_script(&format!("for p in {}; do {each}; done", paths.join(" ")))
}

/// The PowerShell command that does the same on windows, launcher files included.
fn windows_removal(remote: &RemoteRepo, unit: &str) -> Result<String, String> {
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
         if ($i.Attributes -band 1) { $i.Attributes = $i.Attributes -bxor 1 }; $i.Delete() }";
    let found = format!(
        "if (Test-Path -LiteralPath '{folder}') {{ \
         foreach ($i in @(Get-ChildItem -LiteralPath '{folder}' -Force)) {{ \
         if ($i.Name -match '^{unit}(\\.git|\\.[0-9]+\\.cmd)?$') {{ Remove-Tree $i; $i.Name }} }} }}"
    );
    let script = format!("$ErrorActionPreference = 'Stop'; {remove}; {found}");
    Ok(format!("powershell -NoProfile -Command \"{script}\""))
}

/// Removes the folders of `unit` on the device and gives the names that were there.
/// No reason holds what ssh or the device printed: that may name the address, the user or the key.
pub fn remove_remote_unit(remote: &RemoteRepo, unit: &str) -> Result<Vec<String>, String> {
    for name in [remote.project.as_str(), unit] {
        if !plain_name(name) {
            return Err(format!("bad project or unit name {name:?}"));
        }
    }
    let command = if remote.os == Os::Windows {
        windows_removal(remote, unit)?
    } else {
        linux_removal(remote, unit)
    };
    let id = remote.device.id.as_str();
    let output = run(&remote.device.target, &command, b"", LIMIT).map_err(|error| {
        let why = match error {
            SshRunError::Unreachable(_) => "it is unreachable".to_string(),
            other => other.to_string(),
        };
        format!("no answer from the device {id}: {why}")
    })?;
    if output.code != 0 {
        let code = output.code;
        return Err(format!("the removal on the device {id} failed with exit code {code}"));
    }
    let printed = String::from_utf8_lossy(&output.stdout);
    Ok(printed.lines().map(str::to_string).collect())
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
}
