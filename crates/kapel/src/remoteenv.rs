//! The environment package of a project on an ssh device, kept in a bare repository there (R-083, R-037, R-061).

use std::sync::Arc;

use kapel_device::sshrun::SshOutput;
use kapel_env::devicecheck::{DeviceReport, Gate, check_device};
use kapel_env::package::{Package, Version, plan_install};
use kapel_journal::Event;
use kapel_project::localproject::LocalProject;

use crate::drive::EnvCheck;
use crate::envcheck;
use crate::remoteclone::{RemoteRepo, plain_name};

const REF: &str = "refs/kapel/environment";

/// The bare repository on the device that holds the installed package.
fn repository(remote: &RemoteRepo) -> Result<String, String> {
    if !plain_name(&remote.project) {
        return Err(format!("bad project name {:?}", remote.project));
    }
    Ok(format!("{}/{}/.environment.git", remote.device.root, remote.project))
}

fn failed(step: &str, output: &SshOutput) -> String {
    format!("{step} failed with exit code {}: {}", output.code, output.stderr)
}

/// Runs git on the device; a non-zero exit is an error. Gives the stdout.
fn checked(remote: &RemoteRepo, args: &[&str], input: &[u8]) -> Result<Vec<u8>, String> {
    let output = remote.git(args, &[], input)?;
    if output.code != 0 {
        return Err(failed(&format!("git {}", args.join(" ")), &output));
    }
    Ok(output.stdout)
}

/// Git's exit code when it dies on what it reads.
const GIT_FATAL: i32 = 128;

/// Why the installed package was not read; `broken` when it is there but damaged or invalid.
struct Unread {
    broken: bool,
    error: String,
}

impl Unread {
    fn broken(error: String) -> Self {
        Self { broken: true, error }
    }
}

impl From<String> for Unread {
    /// An error before git answered, such as an unreachable device, says nothing about the package.
    fn from(error: String) -> Self {
        Self { broken: false, error }
    }
}

/// The installed package; a missing repository or ref is `None`, anything unreadable or invalid an error.
/// Reading creates nothing on the device.
pub fn installed(remote: &RemoteRepo) -> Result<Option<Package>, String> {
    read(remote).map_err(|unread| unread.error)
}

fn read(remote: &RemoteRepo) -> Result<Option<Package>, Unread> {
    let repository = repository(remote)?;
    // `-C` tells an absent folder from one that is there but is no repository.
    let args = ["-C", &repository, "--git-dir=.", "cat-file", "blob", REF];
    let output = remote.git(&args, &[], b"")?;
    if output.code != 0 {
        if output.stderr == format!("fatal: cannot change to '{repository}': No such file or directory") {
            return Ok(None);
        }
        // Only git's exact words for an absent ref; a broken ref adds a warning and stays an error.
        if output.stderr == format!("fatal: Not a valid object name {REF}") {
            return Ok(None);
        }
        return Err(Unread {
            broken: output.code == GIT_FATAL,
            error: failed("reading the installed package", &output),
        });
    }
    let package: Package =
        serde_json::from_slice(&output.stdout).map_err(|e| Unread::broken(format!("installed package: {e}")))?;
    package
        .validate()
        .map_err(|e| Unread::broken(format!("installed package: {e:?}")))?;
    Ok(Some(package))
}

/// Installs the project's package when none is installed or the installed one is older.
pub fn ensure(remote: &RemoteRepo, project: &LocalProject) -> Result<(), String> {
    let target = envcheck::package(project)?;
    let old = installed(remote)?;
    if old.as_ref().is_some_and(|old| old.version >= target.version) {
        return Ok(());
    }
    let plan = plan_install(&target, old.as_ref()).map_err(|e| format!("install refused: {e:?}"))?;
    if plan.needs_owner_word() {
        return Err("install needs the owner's word".into());
    }
    let repository = repository(remote)?;
    // Init is harmless on an existing repository and makes the missing one, with its parents.
    checked(remote, &["init", "-q", "--bare", &repository], b"")?;
    let dir = format!("--git-dir={repository}");
    let text = serde_json::to_vec(&target).map_err(|e| e.to_string())?;
    let id = checked(remote, &[&dir, "hash-object", "-w", "--stdin"], &text)?;
    let id = String::from_utf8_lossy(&id);
    checked(remote, &[&dir, "update-ref", REF, id.trim()], b"")?;
    Ok(())
}

/// Whether the device holds the expected version; any error leaves the version unknown and blocks.
pub fn check(remote: &RemoteRepo, expected: Version) -> Gate {
    judge(remote, expected, installed(remote).ok().flatten().map(|p| p.version))
}

fn judge(remote: &RemoteRepo, expected: Version, version: Option<Version>) -> Gate {
    let report = DeviceReport {
        device: remote.device.id.as_str().into(),
        version,
    };
    check_device(expected, &report)
}

/// [`envcheck::driver_check`] for the package on the device; the event names the device.
pub(crate) fn driver_check(remote: Arc<RemoteRepo>, project: LocalProject) -> Result<EnvCheck, String> {
    ensure(&remote, &project)?;
    let expected = envcheck::package(&project)?.version;
    Ok(Box::new(move || answer(&remote, &project, expected)))
}

/// `None` when the device holds `expected`, otherwise the event that says why not; a blocked device is
/// installed again so that a later answer passes.
pub(crate) fn answer(remote: &RemoteRepo, project: &LocalProject, expected: Version) -> Option<Event> {
    let found = read(remote);
    let broken = found.as_ref().is_err_and(|unread| unread.broken);
    let version = found.ok().flatten().map(|p| p.version);
    let mut event = envcheck::blocked_event(&judge(remote, expected, version))?;
    envcheck::mark_owner(&mut event, broken, version, expected);
    event.device = Some(remote.device.id.as_str().into());
    if let Err(error) = ensure(remote, project) {
        eprintln!("kapel serve: the environment package is not installed on the device: {error}");
    }
    Some(event)
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod tests {
    use super::*;
    use crate::remoteclone::tests::{Fixture, LOCAL_SH};
    use kapel_env::devicecheck::BlockReason;
    use kapel_project::localproject::parse_project;
    use std::path::PathBuf;

    pub(crate) fn project(version: u32) -> LocalProject {
        let text = format!(
            "name = \"p\"\nplan = \"a\"\nrequirements = \"b\"\nmain_branch = \"main\"\nunits_folder = \"u\"\n\
             required_systems = [\"linux\"]\nenv_version = \"{version}\"\n\
             [roles.executor]\nmodel = \"m\"\neffort = \"medium\"\n\
             [roles.reviewer]\nmodel = \"m\"\neffort = \"high\"\n"
        );
        parse_project(&text).unwrap()
    }

    fn blocked(expected: u32, found: Option<u32>) -> Gate {
        Gate::Blocked {
            reason: BlockReason::PackageVersion {
                expected: Version(expected),
                found: found.map(Version),
            },
        }
    }

    #[test]
    fn nothing_installed_blocks_until_ensure_installs() {
        let fixture = Fixture::new("env-none", LOCAL_SH);
        let remote = fixture.remote();
        assert_eq!(installed(&remote), Ok(None));
        assert_eq!(check(&remote, Version(2)), blocked(2, None));
        // Neither read left a repository, or a folder for it, on the device.
        assert!(!fixture.0.join("root").exists());
        assert_eq!(ensure(&remote, &project(2)), Ok(()));
        assert_eq!(check(&remote, Version(2)), Gate::Allowed);
        assert_eq!(installed(&remote), envcheck::package(&project(2)).map(Some));
    }

    #[test]
    fn an_older_version_blocks_until_ensure() {
        let fixture = Fixture::new("env-older", LOCAL_SH);
        let remote = fixture.remote();
        assert_eq!(ensure(&remote, &project(1)), Ok(()));
        assert_eq!(check(&remote, Version(2)), blocked(2, Some(1)));
        assert_eq!(ensure(&remote, &project(2)), Ok(()));
        assert_eq!(check(&remote, Version(2)), Gate::Allowed);
    }

    #[test]
    fn a_newer_version_stays_blocked_after_ensure() {
        let fixture = Fixture::new("env-newer", LOCAL_SH);
        let remote = fixture.remote();
        assert_eq!(ensure(&remote, &project(3)), Ok(()));
        assert_eq!(ensure(&remote, &project(2)), Ok(()));
        assert_eq!(check(&remote, Version(2)), blocked(2, Some(3)));
    }

    #[test]
    fn the_driver_check_withholds_once_for_an_older_version() {
        let fixture = Fixture::new("env-driver", LOCAL_SH);
        let remote = Arc::new(fixture.remote());
        let mut check = driver_check(remote.clone(), project(2)).unwrap();
        assert_eq!(check(), None);
        // The device goes back to an older package.
        std::fs::remove_dir_all(repository(&remote).unwrap()).unwrap();
        assert_eq!(ensure(&remote, &project(1)), Ok(()));
        let event = check().unwrap();
        assert_eq!(event.kind, "unit_withheld");
        assert_eq!(event.device.as_deref(), Some("dev-a"));
        assert_eq!(check(), None);
    }

    #[test]
    fn the_driver_check_marks_a_newer_or_damaged_package_but_not_an_unreachable_device() {
        let script = format!(r#"[ -e "$0.down" ] && {{ echo 'no route' >&2; exit 255; }}; {LOCAL_SH}"#);
        let fixture = Fixture::new("env-owner", &script);
        let remote = Arc::new(fixture.remote());
        let mut check = driver_check(remote.clone(), project(2)).unwrap();
        let mut needs_owner = || check().unwrap().data.unwrap()["needs_owner"].clone();
        std::fs::remove_dir_all(repository(&remote).unwrap()).unwrap();
        assert_eq!(ensure(&remote, &project(3)), Ok(()));
        assert_eq!(needs_owner(), "newer");
        std::fs::write(PathBuf::from(repository(&remote).unwrap()).join(REF), "damaged\n").unwrap();
        assert_eq!(needs_owner(), "broken");
        std::fs::write(fixture.0.join("ssh.down"), "").unwrap();
        assert!(needs_owner().is_null());
    }

    #[test]
    fn an_unreachable_device_blocks() {
        let fixture = Fixture::new("env-unreachable", "echo 'no route' >&2; exit 255");
        let remote = fixture.remote();
        let error = Err("the device is unreachable: no route".to_string());
        assert_eq!(installed(&remote), error);
        assert_eq!(ensure(&remote, &project(2)), error.map(|_: Option<Package>| ()));
        assert_eq!(check(&remote, Version(2)), blocked(2, None));
    }
}
