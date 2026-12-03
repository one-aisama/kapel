//! The folder list of a Windows ssh device, read with PowerShell (R-142, R-133).

use crate::pagessshfolders::{on_device, refused};
use kapel_core::pages::Refusal;
use kapel_device::SshDevice;
use kapel_link::Folders;
use kapel_project::folders::FolderError;

/// Whether `path` starts with a drive letter, a colon and a slash or a backslash.
pub fn drive_absolute(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

/// The PowerShell command that prints the direct subfolders of `path`, one name per line, in UTF-8.
fn command(path: &str) -> Result<String, Refusal> {
    // cmd reads the first five inside double quotes; PowerShell takes the curly marks for its single quote.
    if path.contains([
        '"', '%', '\r', '\n', '\0', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}',
    ]) {
        return Err(Refusal::Refused(format!("this folder cannot be quoted: {path}")));
    }
    let path = path.replace('\'', "''");
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; \
         if (-not (Test-Path -LiteralPath '{path}')) {{ exit 3 }}; \
         if (-not (Test-Path -LiteralPath '{path}' -PathType Container)) {{ exit 4 }}; \
         try {{ Get-ChildItem -LiteralPath '{path}' -Directory -Force | \
         ForEach-Object {{ [Console]::Out.WriteLine($_.Name) }} }} catch {{ exit 5 }}"
    );
    Ok(format!("powershell -NoProfile -Command \"{script}\""))
}

/// The sorted direct subfolders of `path`; an empty path means the root folder of the device config.
pub fn list(device: &SshDevice, path: &str) -> Result<Folders, Refusal> {
    let path = if path.is_empty() { &device.root } else { path };
    if !drive_absolute(path) {
        return Err(refused(FolderError::NotAbsolute));
    }
    let stdout = on_device(device, &command(path)?)?;
    // Names that are not UTF-8 are left out, as on this device.
    let lines = stdout.split(|byte| *byte == b'\n');
    let names = lines.map(|line| line.strip_suffix(b"\r").unwrap_or(line));
    let names = names.filter(|name| !name.is_empty());
    let mut entries: Vec<String> = names.filter_map(|name| String::from_utf8(name.to_vec()).ok()).collect();
    entries.sort();
    Ok(Folders {
        path: path.to_string(),
        entries,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use crate::pagessshfolders::list;
    use crate::remoteclone::tests::Fixture;
    use kapel_core::pages::Refusal;

    #[test]
    fn the_folders_of_a_windows_device_are_listed_sorted() -> Result<(), Box<dyn std::error::Error>> {
        let seen = r#"for last; do :; done; printf '%s' "$last" > "$0.seen"; printf 'src\r\n.hidden\r\nA b\r\n'"#;
        let fixture = Fixture::new("folders-windows", seen);
        let mut device = fixture.remote().device;
        device.root = "C:/work".to_string();
        let listed = list(&device, "").map_err(|why| format!("{why:?}"))?;
        let names = [".hidden", "A b", "src"].map(String::from).to_vec();
        assert_eq!((listed.path, listed.entries), ("C:/work".to_string(), names));
        list(&device, r"d:\it's").map_err(|why| format!("{why:?}"))?;
        let command = std::fs::read_to_string(fixture.0.join("ssh.seen"))?;
        assert!(command.starts_with("powershell -NoProfile -Command \""), "{command}");
        let part = r"Get-ChildItem -LiteralPath 'd:\it''s' -Directory -Force";
        assert!(command.contains(part), "{command}");
        assert_eq!(command.matches('"').count(), 2, "{command}");
        std::fs::remove_file(fixture.0.join("ssh.seen"))?;
        for (path, reason) in [
            ("/work", "the path is not absolute"),
            ("C:work", "the path is not absolute"),
            ("C:/100%", "this folder cannot be quoted: C:/100%"),
        ] {
            assert_eq!(list(&device, path).err(), Some(Refusal::Refused(reason.into())));
        }
        assert!(!fixture.0.join("ssh.seen").exists());
        Ok(())
    }

    #[test]
    fn the_exit_codes_of_a_windows_device_are_refusals_without_the_ssh_words() {
        for (code, reason) in [
            (3, "the folder does not exist"),
            (4, "the path is not a folder"),
            (5, "folder access failed: exit code 5 on the device"),
            (255, "no answer from the device dev-a: it is unreachable"),
        ] {
            let script = format!("echo \"$*\" >&2; exit {code}");
            let fixture = Fixture::new(&format!("folders-windows-{code}"), &script);
            let mut device = fixture.remote().device;
            device.root = "C:/work".to_string();
            let expected = if code == 255 {
                Refusal::Unavailable(reason.into())
            } else {
                Refusal::Refused(reason.into())
            };
            assert_eq!(list(&device, "").err(), Some(expected));
        }
    }
}
