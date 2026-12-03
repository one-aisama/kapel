//! The folder browser of an ssh device as the pages ask for it: list and create folders over ssh (R-142).

use crate::pagessshfolderswin;
use kapel_core::pages::Refusal;
use kapel_device::{SshDevice, SshRunError, linux_script, quote_sh, run};
use kapel_link::Folders;
use kapel_project::folders::FolderError;
use std::time::Duration;

/// How long one folder command may take.
const LIMIT: Duration = Duration::from_secs(30);

pub(crate) fn refused(error: FolderError) -> Refusal {
    Refusal::Refused(error.to_string())
}

/// Runs `command` on `device` and gives its stdout.
/// No reason holds what ssh or the device printed: that may name the address, the user or the key.
pub(crate) fn on_device(device: &SshDevice, command: &str) -> Result<Vec<u8>, Refusal> {
    let output = run(&device.target, command, b"", LIMIT).map_err(|error| {
        let why = match error {
            SshRunError::Unreachable(_) => "it is unreachable".to_string(),
            other => other.to_string(),
        };
        Refusal::Unavailable(format!("no answer from the device {}: {why}", device.id.as_str()))
    })?;
    match output.code {
        0 => Ok(output.stdout),
        3 => Err(refused(FolderError::Missing)),
        4 => Err(refused(FolderError::NotAFolder)),
        6 => Err(refused(FolderError::Exists)),
        code => Err(refused(FolderError::Io(format!("exit code {code} on the device")))),
    }
}

/// The start of a script: ends it unless `path` is an existing folder.
fn existing(path: &str) -> String {
    let path = quote_sh(path);
    format!("[ -e {path} ] || exit 3; [ -d {path} ] || exit 4; ")
}

/// The sorted direct subfolders of `path`; an empty path means the root folder of the device config.
pub fn list(device: &SshDevice, path: &str) -> Result<Folders, Refusal> {
    // A root that starts with a drive letter marks a Windows device.
    if pagessshfolderswin::drive_absolute(&device.root) {
        return pagessshfolderswin::list(device, path);
    }
    let path = if path.is_empty() { &device.root } else { path };
    if !path.starts_with('/') {
        return Err(refused(FolderError::NotAbsolute));
    }
    let script = existing(path)
        + &format!("cd {} && ls . >/dev/null || exit 5; ", quote_sh(path))
        + r#"for f in * .*; do case $f in .|..) ;; *) if [ -d "$f" ]; then printf '%s\0' "$f"; fi ;; esac; done"#;
    let stdout = on_device(device, &linux_script(&script))?;
    // Names that are not UTF-8 are left out, as on this device.
    let names = stdout.split(|byte| *byte == 0).filter(|name| !name.is_empty());
    let mut entries: Vec<String> = names.filter_map(|name| String::from_utf8(name.to_vec()).ok()).collect();
    entries.sort();
    Ok(Folders {
        path: path.to_string(),
        entries,
    })
}

/// Creates the folder named by the full path `path`; its parent must exist.
pub fn create(device: &SshDevice, path: &str) -> Result<(), Refusal> {
    if pagessshfolderswin::drive_absolute(&device.root) {
        return pagessshfolderswin::create(device, path);
    }
    if !path.starts_with('/') {
        return Err(refused(FolderError::NotAbsolute));
    }
    let split = path.trim_end_matches('/').rsplit_once('/');
    let Some((parent, _)) = split.filter(|(_, name)| !matches!(name.trim(), "" | "." | "..")) else {
        return Err(refused(FolderError::BadName));
    };
    let parent = if parent.is_empty() { "/" } else { parent };
    let path = quote_sh(path);
    let script = existing(parent) + &format!("[ -e {path} ] && exit 6; mkdir {path} || exit 5");
    on_device(device, &linux_script(&script)).map(drop)
}

#[cfg(all(test, unix))]
mod tests {
    use crate::host::Host;
    use crate::pageslive::HostLive;
    use crate::serve::tests::Dir;
    use kapel_core::pages::Refusal;
    use kapel_device::parse_ssh_devices;
    use kapel_pages::live::Live;
    use std::sync::Arc;

    /// A stand-in ssh that runs its last argument in the local sh; the address `gone` is unreachable.
    const SSH: &str = r#"#!/bin/sh
for last; do :; done
case "$*" in *@gone*) echo "$*" >&2; exit 255 ;; esac
exec sh -c "$last""#;

    #[test]
    fn folders_of_an_ssh_device_are_listed_and_created() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-sshfolders-{}", std::process::id())));
        let root = dir.0.join("root");
        std::fs::create_dir_all(root.join(".hidden"))?;
        std::fs::write(root.join("file"), "text")?;
        let (ssh, root) = (dir.0.join("ssh"), root.display().to_string());
        // A child sh writes the script, so this process never holds it open for writing.
        let write = r#"printf '%s\n' "$2" > "$1" && chmod +x "$1""#;
        let mut sh = std::process::Command::new("sh");
        let written = sh.args(["-c", write, "sh"]).arg(&ssh).arg(SSH).status()?;
        assert!(written.success());
        let table = |id: &str, address: &str| {
            format!(
                "[[ssh_device]]\nid = '{id}'\nuser = 'someone'\naddress = '{address}'\nkey = '/test-key'\n\
                 root = '{root}'\nprojects = []\nenv_version = '1'\nssh = '{}'\n",
                ssh.display()
            )
        };
        let devices = parse_ssh_devices(&(table("far", "host") + &table("lost", "gone")))?;
        let mut live = HostLive::new(Arc::new(Host::new()?)).with_ssh_devices(devices);
        let quoted = format!("{root}/it's $HOME");
        assert_eq!(live.create_folder("far", &quoted), Ok(()));
        assert_eq!(live.create_folder("far", &format!("{quoted}/b")), Ok(()));
        let listed = live.folders("far", "").map_err(|why| format!("{why:?}"))?;
        assert_eq!(
            (listed.path, listed.entries),
            (root.clone(), vec![".hidden".into(), "it's $HOME".into()])
        );
        let inner = live.folders("far", &quoted).map(|folders| folders.entries);
        assert_eq!(inner, Ok(vec!["b".to_string()]));
        let taken = live.create_folder("far", &quoted);
        assert_eq!(taken, Err(Refusal::Refused("the name is already taken".into())));
        let file = live.folders("far", &format!("{root}/file"));
        assert_eq!(file, Err(Refusal::Refused("the path is not a folder".into())));
        let relative = live.folders("far", "root");
        assert_eq!(relative, Err(Refusal::Refused("the path is not absolute".into())));
        let lost = Refusal::Unavailable("no answer from the device lost: it is unreachable".into());
        assert_eq!(live.folders("lost", ""), Err(lost));
        Ok(())
    }
}
