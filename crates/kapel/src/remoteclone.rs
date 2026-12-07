//! A git handle on a remote device: the unit folder and the bare repository outside the agent's reach (R-005, R-015).

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use kapel_device::sshconfig::SshDevice;
use kapel_device::sshrun::{self, SshOutput};
use kapel_device::{Os, command_line};
use kapel_wire::unitclone::{NO_PUSH, placeholder_exclude};

use crate::remotefile;

/// The longest one git command on the device may take.
const LIMIT: Duration = Duration::from_secs(600);

/// The repositories of one project on one ssh device.
#[derive(Debug, Clone)]
pub struct RemoteRepo {
    pub device: SshDevice,
    pub os: Os,
    pub project: String,
}

impl RemoteRepo {
    /// The folder the agent of `unit` works in.
    pub fn folder(&self, unit: &str) -> String {
        format!("{}/{}/{unit}", self.device.root, self.project)
    }

    /// The bare repository of `unit` that Kapel keeps outside the agent's write root.
    pub fn judge(&self, unit: &str) -> String {
        format!("{}.git", self.folder(unit))
    }

    /// Runs git with `args` on the device; a non-zero exit of git is still an output.
    pub fn git(&self, args: &[&str], env: &[(&str, &str)], input: &[u8]) -> Result<SshOutput, String> {
        let argv: Vec<&str> = std::iter::once("git").chain(args.iter().copied()).collect();
        let english = [("LC_ALL", "C"), ("LANG", "C")];
        let env: Vec<(&str, &str)> = english.iter().copied().chain(env.iter().copied()).collect();
        let line = command_line(self.os, &env, &argv).map_err(|error| error.to_string())?;
        sshrun::run(&self.device.target, &line, input, LIMIT).map_err(|error| error.to_string())
    }

    /// Like `git` without env, but a non-zero exit is an error.
    fn checked(&self, args: &[&str], input: &[u8]) -> Result<(), String> {
        let output = self.git(args, &[], input)?;
        if output.code == 0 {
            return Ok(());
        }
        Err(failure(args, output.code, &output.stderr))
    }
}

fn failure(args: &[&str], code: i32, stderr: &str) -> String {
    format!("git {} failed with exit code {code}: {}", args.join(" "), stderr.trim())
}

/// A project or unit name that is one plain path part and cannot be taken for an option.
pub(crate) fn plain_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    !name.is_empty() && !name.starts_with('-') && name.chars().all(allowed)
}

/// Runs git on the core in `repo` and gives its stdout.
pub(crate) fn core_git(repo: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut git = Command::new("git");
    git.env("LC_ALL", "C").env("LANG", "C");
    git.arg("-C").arg(repo).args(args);
    let output = git.output().map_err(|error| format!("cannot run git: {error}"))?;
    if output.status.success() {
        return Ok(output.stdout);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let code = output.status.code().unwrap_or(-1);
    Err(failure(args, code, &stderr))
}

/// Makes the judge repository and the folder of `unit` on the device, at commit `base` of `repo`.
/// On an error the caller records no base; nothing on the device is deleted.
pub fn create(remote: &RemoteRepo, repo: &Path, unit: &str, base: &str) -> Result<(), String> {
    for name in [remote.project.as_str(), unit] {
        if !plain_name(name) {
            return Err(format!("bad project or unit name {name:?}"));
        }
    }
    if ![40, 64].contains(&base.len()) || !base.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("bad base commit id {base:?}"));
    }
    let base_ref = format!("refs/kapel/base/{unit}");
    core_git(repo, &["update-ref", &base_ref, base])?;
    let bundle = core_git(repo, &["bundle", "create", "-q", "-", &base_ref])?;
    let (folder, judge) = (remote.folder(unit), remote.judge(unit));
    let branch = format!("unit/{unit}");
    remote.checked(&["init", "-q", "--bare", &judge], b"")?;
    // Git on Windows cannot read a bundle from stdin, so it goes through a file.
    let file = format!("{judge}/kapel-base.bundle");
    let unbundled = remotefile::put(remote, &file, &bundle)
        .and_then(|()| remote.checked(&["-C", &judge, "bundle", "unbundle", &file], b""));
    let removed = remotefile::remove(remote, &file);
    unbundled.and(removed)?;
    remote.checked(
        &["-C", &judge, "update-ref", &format!("refs/heads/{branch}"), base],
        b"",
    )?;
    let mut clone = vec!["clone", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "-q"];
    // A plain push from the folder must not reach its origin (R-077): see `NO_PUSH`.
    clone.extend(["-c", NO_PUSH]);
    clone.extend(["--local", "--no-hardlinks", "--branch", &branch, "--", &judge, &folder]);
    remote.checked(&clone, b"")?;
    // Git may run in the folder here only because no agent has had it yet (R-077).
    for (key, value) in [("user.name", "Kapel executor"), ("user.email", "kapel@localhost")] {
        remote.checked(&["-C", &folder, "config", key, value], b"")?;
    }
    let text = placeholder_exclude(repo, base).map_err(|error| error.to_string())?;
    let exclude = format!("{folder}/.git/info/exclude");
    if remotefile::put(remote, &exclude, text.as_bytes()).is_err() {
        // A clone made without git's templates has no info folder; this git command makes it.
        remote.checked(&["-C", &folder, "update-server-info"], b"")?;
        remotefile::put(remote, &exclude, text.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
#[cfg(unix)]
pub(crate) mod tests {
    use super::*;
    use kapel_device::{DeviceId, Kind, SshTarget};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A temp folder with a stand-in ssh.
    pub(crate) struct Fixture(pub(crate) PathBuf);

    impl Fixture {
        /// `script` is the body of the stand-in ssh.
        pub(crate) fn new(name: &str, script: &str) -> Self {
            static COUNTER: AtomicUsize = AtomicUsize::new(0);
            let count = COUNTER.fetch_add(1, Ordering::SeqCst);
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            let folder = std::env::temp_dir().join(format!(
                "kapel-remoteclone-{}-{count}-{nanos}-{name}",
                std::process::id()
            ));
            // A stale folder of a killed run with the same process number.
            drop(std::fs::remove_dir_all(&folder));
            std::fs::create_dir_all(folder.join("repo")).unwrap();
            // A child sh writes the script, so this process never holds it open for writing.
            let write = r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod +x "$1""#;
            let mut sh = Command::new("sh");
            sh.args(["-c", write, "sh"]).arg(folder.join("ssh")).arg(script);
            assert!(sh.status().unwrap().success());
            Self(folder)
        }

        pub(crate) fn remote(&self) -> RemoteRepo {
            let target = SshTarget::new("builder", "host.example", self.0.join("test-key"), None).unwrap();
            let device = SshDevice {
                id: DeviceId::new("dev-a").unwrap(),
                target: target.with_program(self.0.join("ssh").to_str().unwrap()),
                root: self.0.join("root").to_str().unwrap().to_string(),
                projects: vec!["proj-a".into()],
                env_version: "0.1".into(),
                kind: Kind::Own,
                limiter: Vec::new(),
                busy_code: 78,
            };
            RemoteRepo {
                device,
                os: Os::Linux,
                project: "proj-a".into(),
            }
        }

        /// A core repository with one commit of a CRLF file; gives the commit id.
        pub(crate) fn commit(&self) -> String {
            let repo = self.0.join("repo");
            std::fs::write(repo.join("crlf.txt"), "one\r\ntwo\r\n").unwrap();
            core_git(&repo, &["init", "-q"]).unwrap();
            core_git(&repo, &["-c", "core.autocrlf=false", "add", "crlf.txt"]).unwrap();
            let identity = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
            let commit = ["-c", "commit.gpgsign=false", "commit", "-q", "-m", "one"];
            core_git(&repo, &[&identity[..], &commit[..]].concat()).unwrap();
            let id = core_git(&repo, &["rev-parse", "HEAD"]).unwrap();
            String::from_utf8(id).unwrap().trim().to_string()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    pub(crate) const LOCAL_SH: &str = r#"for last; do :; done; exec sh -c "$last""#;

    #[test]
    fn the_folder_and_the_judge_are_under_the_device_root() {
        let fixture = Fixture::new("paths", LOCAL_SH);
        let (remote, root) = (fixture.remote(), fixture.0.join("root").display().to_string());
        assert_eq!(remote.folder("U-1"), format!("{root}/proj-a/U-1"));
        assert_eq!(remote.judge("U-1"), format!("{root}/proj-a/U-1.git"));
    }

    #[test]
    fn git_runs_through_the_stand_in_and_a_failure_is_an_output() {
        let fixture = Fixture::new("run", LOCAL_SH);
        let remote = fixture.remote();
        let output = remote.git(&["--version"], &[], b"").unwrap();
        assert_eq!(output.code, 0);
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("git version"));
        let bad = remote.git(&["no-such-command"], &[], b"").unwrap();
        assert_ne!(bad.code, 0);
        assert!(bad.stderr.contains("no-such-command"), "{}", bad.stderr);
    }

    #[test]
    fn checked_names_the_git_words_and_the_stderr() {
        let fixture = Fixture::new("checked", LOCAL_SH);
        let remote = fixture.remote();
        assert_eq!(remote.checked(&["--version"], b""), Ok(()));
        let error = remote.checked(&["no-such-command", "-q"], b"").unwrap_err();
        assert!(
            error.starts_with("git no-such-command -q failed with exit code "),
            "{error}"
        );
        assert!(error.contains("not a git command"), "{error}");
        assert_eq!(
            failure(&["a", "b"], 3, " oops \n"),
            "git a b failed with exit code 3: oops"
        );
    }

    #[test]
    fn git_prints_english_words_under_a_russian_locale() {
        let russian = format!("export LC_ALL=ru_RU.UTF-8 LANG=ru_RU.UTF-8; {LOCAL_SH}");
        let fixture = Fixture::new("english", &russian);
        let bad = fixture.remote().git(&["no-such-command"], &[], b"").unwrap();
        assert!(bad.stderr.contains("not a git command"), "{}", bad.stderr);
    }

    #[test]
    fn only_plain_names_pass() {
        for good in ["U-1", "proj_a", "x"] {
            assert!(plain_name(good), "{good}");
        }
        for bad in ["", "-x", "a/b", "..", "a b", "\u{e9}"] {
            assert!(!plain_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_clone_is_on_the_unit_branch_at_base_with_exact_bytes_config_and_identity() {
        let fixture = Fixture::new("clone", LOCAL_SH);
        let base = fixture.commit();
        let remote = fixture.remote();
        create(&remote, &fixture.0.join("repo"), "U-1", &base).unwrap();
        let folder = PathBuf::from(remote.folder("U-1"));
        assert_eq!(remote.judge("U-1"), format!("{}.git", folder.display()));
        for (args, expected) in [
            (&["symbolic-ref", "HEAD"][..], "refs/heads/unit/U-1"),
            (&["rev-parse", "HEAD"], base.as_str()),
            (&["config", "--local", "core.autocrlf"], "false"),
            (&["config", "--local", "core.eol"], "lf"),
            (
                &["config", "--local", "remote.origin.pushurl"],
                "kapel-queue-only://push-refused",
            ),
            (&["config", "--local", "user.name"], "Kapel executor"),
            (&["config", "--local", "user.email"], "kapel@localhost"),
        ] {
            let printed = core_git(&folder, args).unwrap();
            assert_eq!(printed, format!("{expected}\n").into_bytes(), "{args:?}");
        }
        assert_eq!(std::fs::read(folder.join("crlf.txt")).unwrap(), b"one\r\ntwo\r\n");
        let again = create(&remote, &fixture.0.join("repo"), "U-1", &base).unwrap_err();
        let line = "git clone -c core.autocrlf=false -c core.eol=lf -q \
                    -c remote.origin.pushurl=kapel-queue-only://push-refused --local ";
        assert!(again.starts_with(line), "{again}");
        assert!(again.contains("already exists"), "{again}");
        assert!(folder.join("crlf.txt").exists());
    }

    #[test]
    fn a_git_that_cannot_read_stdin_gets_the_folder_and_no_bundle_file_is_left() {
        // Refuses stdin as git on Windows does; with the file `broken` beside it, every unbundle.
        let shim = Fixture::new(
            "stdin-git",
            r#"case "$*" in
*"bundle unbundle -") echo "could not open '-'" >&2; exit 1;;
*"bundle unbundle "*) [ ! -e "${0%/*}/broken" ] || { echo broken >&2; exit 1; };;
esac
PATH=${PATH#*:} exec git "$@""#,
        );
        std::fs::rename(shim.0.join("ssh"), shim.0.join("git")).unwrap();
        let path = format!(r#"PATH="{}:$PATH"; {LOCAL_SH}"#, shim.0.display());
        let fixture = Fixture::new("stdin", &path);
        let base = fixture.commit();
        let (remote, repo) = (fixture.remote(), fixture.0.join("repo"));
        let refused = remote.git(&["bundle", "unbundle", "-"], &[], b"").unwrap();
        assert_eq!((refused.code, refused.stderr.trim()), (1, "could not open '-'"));
        create(&remote, &repo, "U-1", &base).unwrap();
        let head = core_git(Path::new(&remote.folder("U-1")), &["rev-parse", "HEAD"]).unwrap();
        assert_eq!(head, format!("{base}\n").into_bytes());
        assert!(!Path::new(&remote.judge("U-1")).join("kapel-base.bundle").exists());
        std::fs::write(shim.0.join("broken"), "").unwrap();
        let error = create(&remote, &repo, "U-2", &base).unwrap_err();
        assert!(
            error.contains("kapel-base.bundle failed with exit code 1: broken"),
            "{error}"
        );
        assert!(Path::new(&remote.judge("U-2")).exists());
        assert!(!Path::new(&remote.judge("U-2")).join("kapel-base.bundle").exists());
    }

    #[test]
    fn the_exclude_file_hides_the_sandbox_placeholders_with_and_without_git_templates() {
        // An empty GIT_TEMPLATE_DIR gives a clone with no info folder.
        let bare = format!("export GIT_TEMPLATE_DIR=; {LOCAL_SH}");
        for (name, script) in [("exclude", LOCAL_SH), ("no-template", &bare)] {
            let fixture = Fixture::new(name, script);
            let base = fixture.commit();
            let remote = fixture.remote();
            create(&remote, &fixture.0.join("repo"), "U-1", &base).unwrap();
            let folder = PathBuf::from(remote.folder("U-1"));
            let exclude = std::fs::read_to_string(folder.join(".git/info/exclude")).unwrap();
            assert!(exclude.lines().any(|line| line == "/.bashrc"), "{exclude}");
        }
    }

    #[test]
    fn bad_names_and_a_bad_base_are_refused() {
        let fixture = Fixture::new("names", LOCAL_SH);
        let base = fixture.commit();
        let (mut remote, repo) = (fixture.remote(), fixture.0.join("repo"));
        for bad in ["", "-x", "a/b", "..", "a b", "\u{e9}"] {
            let error = create(&remote, &repo, bad, &base).unwrap_err();
            assert!(error.starts_with("bad project or unit name"), "{error}");
        }
        for bad in ["", "HEAD", "abc123", &"g".repeat(40)] {
            let error = create(&remote, &repo, "U-1", bad).unwrap_err();
            assert!(error.starts_with("bad base commit id"), "{error}");
        }
        remote.project = "..".into();
        let error = create(&remote, &repo, "U-1", &base).unwrap_err();
        assert!(error.starts_with("bad project or unit name"), "{error}");
        assert!(!fixture.0.join("root").exists());
    }

    #[test]
    fn an_unreachable_device_is_an_error() {
        let fixture = Fixture::new("unreachable", "echo 'no route' >&2; exit 255");
        let base = fixture.commit();
        let result = create(&fixture.remote(), &fixture.0.join("repo"), "U-1", &base);
        assert_eq!(result, Err("the device is unreachable: no route".to_string()));
    }
}
