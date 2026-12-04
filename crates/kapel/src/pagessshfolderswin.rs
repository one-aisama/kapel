//! The folder browser of a Windows ssh device: list and create folders with PowerShell (R-142, R-133).

use crate::pagessshfolders::{on_device, refused};
use kapel_core::pages::Refusal;
use kapel_device::SshDevice;
use kapel_link::Folders;
use kapel_project::folders::FolderError;

/// Whether `path` starts with a drive letter, a colon and a slash or a backslash.
pub fn drive_absolute(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
}

/// `path` as the inside of a single-quoted PowerShell string.
fn quoted(path: &str) -> Result<String, Refusal> {
    // cmd reads the first five inside double quotes; PowerShell takes the curly marks for its single quote.
    if path.contains([
        '"', '%', '\r', '\n', '\0', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}',
    ]) {
        return Err(Refusal::Refused(format!("this folder cannot be quoted: {path}")));
    }
    Ok(path.replace('\'', "''"))
}

/// The PowerShell command that ends unless `path` is an existing folder and then runs `then`.
fn command(path: &str, then: &str) -> Result<String, Refusal> {
    let path = quoted(path)?;
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         [Console]::OutputEncoding = New-Object Text.UTF8Encoding $false; \
         if (-not (Test-Path -LiteralPath '{path}')) {{ exit 3 }}; \
         if (-not (Test-Path -LiteralPath '{path}' -PathType Container)) {{ exit 4 }}; \
         {then}"
    );
    Ok(format!("powershell -NoProfile -Command \"{script}\""))
}

/// The sorted direct subfolders of `path`; an empty path means the root folder of the device config.
pub fn list(device: &SshDevice, path: &str) -> Result<Folders, Refusal> {
    let path = if path.is_empty() { &device.root } else { path };
    if !drive_absolute(path) {
        return Err(refused(FolderError::NotAbsolute));
    }
    let then = format!(
        "try {{ Get-ChildItem -LiteralPath '{}' -Directory -Force | \
         ForEach-Object {{ [Console]::Out.WriteLine($_.Name) }} }} catch {{ exit 5 }}",
        quoted(path)?
    );
    let stdout = on_device(device, &command(path, &then)?)?;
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

/// Creates the folder named by the full path `path`; its parent must exist.
pub fn create(device: &SshDevice, path: &str) -> Result<(), Refusal> {
    if !drive_absolute(path) {
        return Err(refused(FolderError::NotAbsolute));
    }
    let path = path.trim_end_matches(['/', '\\']);
    // Windows drops trailing dots and spaces, so a name that ends in one would not be the folder made.
    let split = path.rsplit_once(['/', '\\']);
    let Some((parent, _)) = split.filter(|(_, name)| !name.ends_with(['.', ' '])) else {
        return Err(refused(FolderError::BadName));
    };
    // A drive letter alone is the current folder of that drive, not its root.
    let root = if parent.ends_with(':') { "/" } else { "" };
    let path = quoted(path)?;
    let then = format!(
        "if (Test-Path -LiteralPath '{path}') {{ exit 6 }}; \
         try {{ $null = [IO.Directory]::CreateDirectory('{path}') }} catch {{ exit 5 }}"
    );
    on_device(device, &command(&format!("{parent}{root}"), &then)?).map(drop)
}

#[cfg(all(test, unix))]
mod tests {
    use crate::pagessshfolders::{create, list};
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

    #[test]
    fn a_folder_is_created_on_a_windows_device_with_the_linux_refusals() -> Result<(), Box<dyn std::error::Error>> {
        let seen = r#"for last; do :; done; printf '%s' "$last" > "$0.seen""#;
        let fixture = Fixture::new("folders-windows-create", seen);
        let mut device = fixture.remote().device;
        device.root = "C:/work".to_string();
        for (path, reason) in [
            ("/work/new", "the path is not absolute"),
            (r"C:\", "the folder name is not allowed"),
            ("C:/work/..", "the folder name is not allowed"),
            ("C:/work/new.", "the folder name is not allowed"),
            ("C:/work/new ", "the folder name is not allowed"),
            (r"C:\work\new. \", "the folder name is not allowed"),
            ("C:/100%", "this folder cannot be quoted: C:/100%"),
        ] {
            assert_eq!(create(&device, path).err(), Some(Refusal::Refused(reason.into())));
        }
        assert!(!fixture.0.join("ssh.seen").exists());
        for (path, parent, made) in [
            (r"C:\work\it's\", r"C:\work", r"C:\work\it''s"),
            ("d:/new", "d:/", "d:/new"),
        ] {
            assert_eq!(create(&device, path), Ok(()));
            let command = std::fs::read_to_string(fixture.0.join("ssh.seen"))?;
            assert!(command.starts_with("powershell -NoProfile -Command \""), "{command}");
            for part in [
                format!("(Test-Path -LiteralPath '{parent}')) {{ exit 3 }}"),
                format!("(Test-Path -LiteralPath '{parent}' -PathType Container)) {{ exit 4 }}"),
                format!("(Test-Path -LiteralPath '{made}') {{ exit 6 }}"),
                format!("[IO.Directory]::CreateDirectory('{made}')"),
            ] {
                assert!(command.contains(&part), "{command}");
            }
            assert_eq!(command.matches('"').count(), 2, "{command}");
        }
        let taken = Fixture::new("folders-windows-taken", "exit 6");
        device.target = taken.remote().device.target;
        let reason = Refusal::Refused("the name is already taken".into());
        assert_eq!(create(&device, "C:/work/new"), Err(reason));
        Ok(())
    }
}
