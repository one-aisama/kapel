//! The project tree of an ssh device pulled into a local folder.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use kapel_device::{Os, linux_script, quote_sh, run};

use crate::remoteclone::RemoteRepo;

/// How long the packing of the tree on the device may take.
const LIMIT: Duration = Duration::from_secs(600);

/// Copies the tree of `device_folder` on the device into the existing folder `local`, without
/// `.git`, `target` and `.kapel/project.toml`; files there are overwritten, other files stay.
pub fn pull_tree(remote: &RemoteRepo, device_folder: &str, local: &Path) -> Result<(), String> {
    let id = remote.device.id.as_str();
    if remote.os == Os::Windows {
        return Err(format!("the template steps need a Linux device: {id} is not one"));
    }
    let pack = format!(
        "tar -C {} -cf - --exclude=.git --exclude=target --exclude=.kapel/project.toml .",
        quote_sh(device_folder)
    );
    let output = run(&remote.device.target, &linux_script(&pack), b"", LIMIT).map_err(|error| error.to_string())?;
    if output.code != 0 {
        return Err(format!(
            "packing the folder on the device {id} failed with exit code {}",
            output.code
        ));
    }
    let mut unpack = Command::new("tar");
    unpack.args(["-x", "--no-same-owner", "-C"]).arg(local);
    let mut child = unpack
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("tar did not start: {error}"))?;
    let sent = child.stdin.take().map(|mut stdin| stdin.write_all(&output.stdout));
    let status = child.wait().map_err(|error| format!("tar did not finish: {error}"))?;
    match (sent, status.code()) {
        (Some(Ok(())), Some(0)) => Ok(()),
        (_, code) => Err(format!(
            "unpacking into the local folder failed with exit code {code:?}"
        )),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    /// A device folder with a file, a nested file, `.git` and a project.toml, and an empty local folder.
    fn tree(fixture: &Fixture) -> Result<(String, std::path::PathBuf), Box<dyn std::error::Error>> {
        let (device, local) = (fixture.0.join("device"), fixture.0.join("local"));
        std::fs::create_dir_all(device.join("sub"))?;
        std::fs::create_dir_all(device.join(".git"))?;
        std::fs::create_dir_all(device.join(".kapel"))?;
        std::fs::create_dir_all(local.join(".kapel"))?;
        std::fs::write(device.join("a.txt"), "device a")?;
        std::fs::write(device.join("sub/b.txt"), "device b")?;
        std::fs::write(device.join(".git/HEAD"), "ref")?;
        std::fs::write(device.join(".kapel/project.toml"), "device")?;
        std::fs::write(local.join(".kapel/project.toml"), "local")?;
        std::fs::write(local.join("keep.txt"), "kept")?;
        Ok((device.display().to_string(), local))
    }

    #[test]
    fn the_files_arrive_without_git_and_the_project_file() -> Outcome {
        let fixture = Fixture::new("pull", LOCAL_SH);
        let (device, local) = tree(&fixture)?;
        pull_tree(&fixture.remote(), &device, &local)?;
        assert_eq!(std::fs::read_to_string(local.join("a.txt"))?, "device a");
        assert_eq!(std::fs::read_to_string(local.join("sub/b.txt"))?, "device b");
        assert_eq!(std::fs::read_to_string(local.join("keep.txt"))?, "kept");
        assert!(!local.join(".git").exists());
        assert_eq!(std::fs::read_to_string(local.join(".kapel/project.toml"))?, "local");
        Ok(())
    }

    #[test]
    fn a_missing_device_folder_is_an_error() -> Outcome {
        let fixture = Fixture::new("pull-missing", LOCAL_SH);
        let (_, local) = tree(&fixture)?;
        let missing = fixture.0.join("nothing").display().to_string();
        let error = pull_tree(&fixture.remote(), &missing, &local).unwrap_err();
        assert!(error.contains("dev-a") && error.contains("exit code"), "{error}");
        Ok(())
    }

    #[test]
    fn a_windows_device_is_refused() -> Outcome {
        let fixture = Fixture::new("pull-windows", LOCAL_SH);
        let mut remote = fixture.remote();
        remote.os = Os::Windows;
        let error = pull_tree(&remote, "C:/x", &fixture.0).unwrap_err();
        assert!(error.contains("the template steps need a Linux device") && error.contains("dev-a"));
        Ok(())
    }
}
