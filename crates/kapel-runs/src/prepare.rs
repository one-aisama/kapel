//! Gate prepare step: dependencies are downloaded outside the sandbox without project code (R-077).

use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::host::Host;
use crate::toolchain::{PinError, read_pin};

/// How often a running command is looked at on Windows.
const POLL: Duration = Duration::from_millis(50);

/// What the program may run before a gate: a closed list, never project text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prepare {
    CargoFetch,
    /// The advisory and registry lists; the gate fetches them itself, after the other prepares.
    Lists,
    /// The Python dependencies of the project; the gate installs them itself, before the steps.
    Dependencies,
}

impl Prepare {
    /// Runs the step for `folder` outside the sandbox, with network. `None` is no result.
    /// `timeout_secs` limits the whole step, all its commands together.
    pub fn run(self, folder: &Path, host: &Host, timeout_secs: u64) -> Option<i32> {
        self.start(folder, host, timeout_secs, None)
    }

    /// Like `run`, and cargo's output goes to the file `log`; a link there starts nothing.
    pub fn run_logged(self, folder: &Path, host: &Host, timeout_secs: u64, log: &Path) -> Option<i32> {
        self.start(folder, host, timeout_secs, Some(log))
    }

    fn start(self, folder: &Path, host: &Host, secs: u64, log: Option<&Path>) -> Option<i32> {
        if matches!(self, Self::Lists | Self::Dependencies) {
            return Some(0);
        }
        if !cfg!(any(target_os = "linux", windows)) || !folder.is_absolute() || secs == 0 {
            return None;
        }
        let deadline = Instant::now().checked_add(Duration::from_secs(secs))?;
        let log = match log {
            Some(path) => Some(new_log(path)?),
            None => None,
        };
        match self {
            Self::CargoFetch => cargo_fetch(folder, host, deadline, log),
            Self::Lists | Self::Dependencies => Some(0),
        }
    }
}

/// An empty file at `log`. The old one is removed and `create_new` never follows a link, so
/// nothing is written to wherever a link put there in between would lead.
fn new_log(log: &Path) -> Option<File> {
    if log.is_symlink() {
        return None;
    }
    if let Err(error) = fs::remove_file(log)
        && error.kind() != ErrorKind::NotFound
    {
        return None;
    }
    File::create_new(log).ok()
}

fn cargo_fetch(folder: &Path, host: &Host, deadline: Instant, log: Option<File>) -> Option<i32> {
    let manifest = folder.join("Cargo.toml");
    // Cargo writes through a link at the lock file or at `target`, to wherever it leads.
    let linked = |name| folder.join(name).is_symlink();
    if ["Cargo.toml", "Cargo.lock", "target"].into_iter().any(linked) {
        return None;
    }
    if let Err(error) = fs::symlink_metadata(&manifest) {
        return (error.kind() == ErrorKind::NotFound).then_some(0);
    }
    let pin = match read_pin(folder) {
        Ok(pin) => pin,
        Err(PinError::Linked) => return None,
        Err(PinError::Refused(reason)) => {
            if let Some(mut file) = log.as_ref() {
                writeln!(file, "error: toolchain pin refused: {reason}").ok()?;
            }
            return Some(1);
        }
    };
    if let Some(pin) = &pin {
        let mut install = isolated("rustup", host, deadline, log.as_ref())?;
        // A self-update would rewrite the user's rustup, or fail in a store's cargo home.
        install.args(pin.install_args()).arg("--no-self-update");
        let code = exit_code(finish(&mut install, deadline)?.status)?;
        if code != 0 {
            return Some(code);
        }
    }
    let pinned = || {
        let mut command = isolated("cargo", host, deadline, log.as_ref())?;
        command.envs(pin.as_ref().map(|pin| ("RUSTUP_TOOLCHAIN", &pin.channel)));
        Some(command)
    };
    let mut locate = pinned()?;
    locate
        .args(["locate-project", "--workspace", "--message-format", "plain"])
        .arg("--manifest-path")
        .arg(&manifest)
        // `finish` takes stdout; stderr stays where `isolated` sent it.
        .stdout(Stdio::piped());
    let located = finish(&mut locate, deadline)?;
    let code = exit_code(located.status)?;
    if code != 0 {
        return Some(code);
    }
    let root = inner_root(folder, &located.stdout)?;
    let mut fetch = pinned()?;
    fetch
        .args(["fetch", "--manifest-path"])
        .arg(&manifest)
        // A lock that is here before the prepare is the committed one, as a gate checks a
        // fresh clone: cargo must not change it.
        .args(root.join("Cargo.lock").exists().then_some("--locked"));
    exit_code(finish(&mut fetch, deadline)?.status)
}

/// The folder of the workspace manifest cargo printed, if it is `folder` or lies under it:
/// cargo reads and writes at the root, for one the lock file.
fn inner_root(folder: &Path, printed: &[u8]) -> Option<PathBuf> {
    let manifest = Path::new(std::str::from_utf8(printed).ok()?.strip_suffix('\n')?);
    let root = fs::canonicalize(manifest.parent()?).ok()?;
    let linked = |name| root.join(name).is_symlink();
    let inside = root.starts_with(fs::canonicalize(folder).ok()?);
    (inside && !["Cargo.toml", "Cargo.lock"].into_iter().any(linked)).then_some(root)
}

/// `program` (cargo, rustup or curl), to be run by `finish`, with a cleared environment; its
/// output goes to `log`. It may take what is left until `deadline`; `None` if nothing is.
pub(crate) fn isolated(program: &str, host: &Host, deadline: Instant, log: Option<&File>) -> Option<Command> {
    // The fetch follows the manifest outside the sandbox: a local URL would copy any readable
    // repository to where a step can read it.
    let protocols = "https:ssh";
    #[cfg(test)]
    let protocols = if host.file_git { "https:ssh:file" } else { protocols };
    let left = deadline.checked_duration_since(Instant::now())?;
    if left.is_zero() {
        return None;
    }
    let mut command = if cfg!(windows) {
        on_windows(program, host)?
    } else {
        under_timeout(program, host, left)
    };
    command
        .env("PATH", &host.path)
        .env("CARGO_HOME", &host.cargo_home)
        .env("RUSTUP_HOME", &host.rustup_home)
        // A link inside a real `target` must not receive the rustc info cache.
        .env("CARGO_CACHE_RUSTC_INFO", "0")
        // Only the git command line holds to the list of protocols; it refuses all others.
        .env("CARGO_NET_GIT_FETCH_WITH_CLI", "true")
        .env("GIT_ALLOW_PROTOCOL", protocols)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(log) = log {
        // One handle for both streams and never a pipe: a left-over child could hold it open.
        command.env("CARGO_TERM_COLOR", "never");
        command.stdout(log.try_clone().ok()?).stderr(log.try_clone().ok()?);
    }
    if let Some(lang) = &host.lang {
        command.env("LANG", lang);
    }
    Some(command)
}

/// `program` under `timeout`, which ends it after `left`.
fn under_timeout(program: &str, host: &Host, left: Duration) -> Command {
    // Whole seconds, rounded up: so never 0, which `timeout` takes as no limit.
    let secs = left.as_secs() + u64::from(left.subsec_nanos() > 0);
    let mut command = Command::new("timeout");
    command
        .args(["-k", "5", &secs.to_string()])
        .arg(program)
        // Cargo and rustup read config files of the current folder, and those can name
        // programs to run: it must never be the project.
        .current_dir("/")
        .env_clear()
        .env("HOME", &host.home);
    command
}

/// `program` on Windows, which has no `timeout` of this kind: `polled` holds the limit.
fn on_windows(program: &str, host: &Host) -> Option<Command> {
    let system_root = PathBuf::from(std::env::var_os("SystemRoot")?);
    let mut command = Command::new(program);
    command
        // The root of the system drive, for the same reason as `/` elsewhere.
        .current_dir(system_root.ancestors().last()?)
        .env_clear()
        .env("SystemRoot", &system_root)
        .env("USERPROFILE", &host.home);
    Some(command)
}

/// Runs a command of `isolated` to its end, with what it wrote to a piped stdout.
pub(crate) fn finish(command: &mut Command, deadline: Instant) -> Option<Output> {
    if cfg!(windows) {
        polled(command, deadline)
    } else {
        command.output().ok()
    }
}

/// Runs `command` until `deadline`; then its process tree is ended and there is no result.
fn polled(command: &mut Command, deadline: Instant) -> Option<Output> {
    let mut child = command.spawn().ok()?;
    // Read aside: a full pipe would stop the child, and a left-over one could hold it open.
    let (send, printed) = mpsc::channel();
    let pipe = child.stdout.take();
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let read = pipe.map_or(Ok(0), |mut pipe| pipe.read_to_end(&mut bytes));
        // Nobody listens after the deadline.
        drop(send.send(read.map(|_| bytes)));
    });
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            _ => {
                end_tree(&mut child);
                return None;
            }
        }
    };
    let left = deadline.saturating_duration_since(Instant::now());
    Some(Output {
        status,
        stdout: printed.recv_timeout(left).ok()?.ok()?,
        stderr: Vec::new(),
    })
}

/// Ends `child` and what it started, with `taskkill` of the system folder.
fn end_tree(child: &mut Child) {
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        let taskkill = Path::new(&system_root).join("System32").join("taskkill.exe");
        let mut kill = Command::new(taskkill);
        kill.args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // There is no result either way.
        drop(kill.status());
    }
    // Should `taskkill` fail, at least the child itself ends.
    drop(child.kill());
    drop(child.wait());
}

fn exit_code(status: ExitStatus) -> Option<i32> {
    let code = status.code()?;
    // On Windows a negative code is that of a crash. Elsewhere 124 is the code of a timeout;
    // 125..=127 mean it failed itself or could not start the command (cargo and rustup do not
    // use them); 128+N means killed by signal N.
    let lost = if cfg!(windows) {
        code < 0
    } else {
        matches!(code, 124..=127 | 129..=192)
    };
    (!lost).then_some(code)
}

#[cfg(all(test, windows))]
mod windows_tests {
    use std::os::windows::fs::symlink_file;

    use super::*;

    const MANIFEST: &str = "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

    /// A fresh folder holding an empty project folder `unit`.
    fn temp(test: &str) -> std::io::Result<PathBuf> {
        let name = format!("kapel-prepare-{}-{test}", std::process::id());
        let root = std::env::temp_dir().join(name);
        fs::create_dir_all(root.join("unit/src"))?;
        Ok(root)
    }

    #[test]
    fn no_manifest_needs_nothing_and_a_zero_limit_gives_no_result() -> std::io::Result<()> {
        let root = temp("empty")?;
        let (unit, host) = (root.join("unit"), Host::from_env());
        assert_eq!(Prepare::CargoFetch.run(&unit, &host, 60), Some(0));
        assert_eq!(Prepare::CargoFetch.run(&unit, &host, 0), None);
        fs::remove_dir_all(root)
    }

    #[test]
    fn package_without_dependencies_is_fetched() -> std::io::Result<()> {
        let root = temp("package")?;
        let unit = root.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        let mut host = Host::from_env();
        host.cargo_home = root.join("cargo-home");
        let log = root.join("log.txt");
        let code = Prepare::CargoFetch.run_logged(&unit, &host, 300, &log);
        assert_eq!(code, Some(0), "{}", fs::read_to_string(&log)?);
        assert!(unit.join("Cargo.lock").is_file());
        fs::remove_dir_all(root)
    }

    #[test]
    fn linked_manifest_is_refused() -> std::io::Result<()> {
        let root = temp("linked")?;
        let target = root.join("Cargo.toml");
        fs::write(&target, MANIFEST)?;
        // A session without the right to make links cannot set this case up.
        if symlink_file(&target, root.join("unit/Cargo.toml")).is_ok() {
            assert_eq!(Prepare::CargoFetch.run(&root.join("unit"), &Host::from_env(), 60), None);
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_command_past_the_deadline_is_ended() {
        let mut slow = Command::new("ping");
        slow.args(["-n", "60", "127.0.0.1"]).stdout(Stdio::piped());
        let started = Instant::now();
        assert!(polled(&mut slow, started + Duration::from_secs(1)).is_none());
        assert!(started.elapsed() < Duration::from_secs(30));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    const MANIFEST: &str = "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";

    /// The result, what the fake rustup and the fake cargo saw, and the log.
    type Fakes = (Option<i32>, String, String, String);

    const PIN: &str = "[toolchain]\nchannel = \"1.90.0\"\ncomponents = [\"clippy\"]\n";

    struct Temp(PathBuf);

    /// An executable shell script at `path`.
    fn fake(path: &Path, body: &str) -> std::io::Result<()> {
        // Another process writes it: a test that forks while this one holds the file open
        // for writing would make running it fail as busy.
        let written = Command::new("sh")
            .args(["-c", "printf '#!/bin/sh\\n%s\\n' \"$1\" > \"$0\" && chmod 755 \"$0\""])
            .arg(path)
            .arg(body)
            .status()?;
        assert!(written.success());
        Ok(())
    }

    impl Temp {
        /// A fresh folder holding an empty project folder `unit`.
        fn new(test: &str) -> std::io::Result<Self> {
            let name = format!("kapel-prepare-{}-{test}", std::process::id());
            let root = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(root.0.join("unit/src"))?;
            Ok(root)
        }

        fn host(&self) -> std::io::Result<Host> {
            let sysroot = Command::new("rustc").args(["--print", "sysroot"]).output()?;
            let sysroot = String::from_utf8_lossy(&sysroot.stdout);
            let mut path = Path::new(sysroot.trim()).join("bin").into_os_string();
            let caller = Host::from_env();
            path.push(":");
            path.push(&caller.path);
            Ok(Host {
                path,
                lang: None,
                home: self.0.clone(),
                cargo_home: self.0.join("cargo-home"),
                rustup_home: caller.rustup_home,
                data_home: self.0.join("data"),
                file_git: false,
            })
        }

        /// A project with `pin` as its toolchain file, and fake `rustup` and `cargo` first
        /// on the path; each leaves a line about its run. Gives the result and the log.
        fn pinned(&self, pin: Option<&str>, rustup_code: i32) -> std::io::Result<Fakes> {
            let unit = self.0.join("unit");
            fs::write(unit.join("Cargo.toml"), MANIFEST)?;
            if let Some(pin) = pin {
                fs::write(unit.join("rust-toolchain.toml"), pin)?;
            }
            let bin = self.0.join("bin");
            fs::create_dir(&bin)?;
            let rustup = format!("echo \"$(pwd) $*\" >> \"$HOME/rustup.txt\"\nexit {rustup_code}");
            let cargo = "echo \"$1 ${RUSTUP_TOOLCHAIN-unset}\" >> \"$HOME/cargo.txt\"\n\
                         [ \"$1\" != locate-project ] || echo \"$HOME/unit/Cargo.toml\"";
            for (name, body) in [("rustup", rustup.as_str()), ("cargo", cargo)] {
                fake(&bin.join(name), body)?;
            }
            let mut host = self.host()?;
            let mut path = bin.into_os_string();
            path.push(":");
            path.push(&host.path);
            host.path = path;
            let log = self.0.join("log.txt");
            let code = Prepare::CargoFetch.run_logged(&unit, &host, 60, &log);
            let read = |name| fs::read_to_string(self.0.join(name)).unwrap_or_default();
            Ok((code, read("rustup.txt"), read("cargo.txt"), read("log.txt")))
        }

        /// A project, and a host whose path is the folder `bin` alone, which holds only a
        /// link to the real `timeout`: no `cargo` or `rustup` of this device is found.
        fn only_timeout_on_path(&self) -> std::io::Result<Host> {
            fs::write(self.0.join("unit/Cargo.toml"), MANIFEST)?;
            let mut host = self.host()?;
            let caller = Host::from_env();
            let mut found = std::env::split_paths(&caller.path);
            let timeout = found.find_map(|dir| Some(dir.join("timeout")).filter(|p| p.is_file()));
            let bin = self.0.join("bin");
            fs::create_dir(&bin)?;
            symlink(timeout.ok_or(ErrorKind::NotFound)?, bin.join("timeout"))?;
            host.path = bin.into_os_string();
            Ok(host)
        }

        fn fetch(&self) -> std::io::Result<Option<i32>> {
            Ok(Prepare::CargoFetch.run(&self.0.join("unit"), &self.host()?, 60))
        }

        fn fetch_logged(&self, log: &Path) -> std::io::Result<Option<i32>> {
            Ok(Prepare::CargoFetch.run_logged(&self.0.join("unit"), &self.host()?, 60, log))
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn no_manifest_needs_nothing() -> std::io::Result<()> {
        assert_eq!(Temp::new("empty")?.fetch()?, Some(0));
        Ok(())
    }

    #[test]
    fn package_without_dependencies_is_fetched() -> std::io::Result<()> {
        let temp = Temp::new("package")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        assert_eq!(temp.fetch()?, Some(0));
        assert!(unit.join("Cargo.lock").is_file());
        Ok(())
    }

    #[test]
    fn project_code_is_not_run() -> std::io::Result<()> {
        let temp = Temp::new("code")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        let wrapper_marker = temp.0.join("wrapper-ran");
        let build_marker = temp.0.join("build-ran");
        let script = unit.join("rustc.sh");
        let text = format!("#!/bin/sh\n: > '{}'\nexec rustc \"$@\"\n", wrapper_marker.display());
        fs::write(&script, text)?;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755))?;
        fs::create_dir(unit.join(".cargo"))?;
        let config = format!("[build]\nrustc = \"{}\"\n", script.display());
        fs::write(unit.join(".cargo/config.toml"), config)?;
        let build = format!("fn main() {{ std::fs::write({build_marker:?}, \"\").unwrap(); }}\n");
        fs::write(unit.join("build.rs"), build)?;
        assert_eq!(temp.fetch()?, Some(0));
        assert!(!wrapper_marker.exists());
        assert!(!build_marker.exists());
        Ok(())
    }

    #[test]
    fn workspace_root_outside_the_folder_gives_no_result() -> std::io::Result<()> {
        // The package names the outer root itself, or cargo finds it in the parent folder.
        for (test, key) in [("named-root", "workspace = \"..\"\n"), ("parent-root", "")] {
            let temp = Temp::new(test)?;
            let unit = temp.0.join("unit");
            fs::write(temp.0.join("Cargo.toml"), "[workspace]\nmembers = [\"unit\"]\n")?;
            fs::write(unit.join("Cargo.toml"), format!("{MANIFEST}{key}"))?;
            fs::write(unit.join("src/lib.rs"), "")?;
            assert_eq!(temp.fetch()?, None, "{test}");
            assert!(!temp.0.join("Cargo.lock").exists(), "{test}");
            assert!(!unit.join("Cargo.lock").exists(), "{test}");
        }
        Ok(())
    }

    #[test]
    fn workspace_rooted_at_the_folder_is_fetched() -> std::io::Result<()> {
        let temp = Temp::new("own-root")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), format!("{MANIFEST}[workspace]\n"))?;
        fs::write(unit.join("src/lib.rs"), "")?;
        assert_eq!(temp.fetch()?, Some(0));
        assert!(unit.join("Cargo.lock").is_file());
        Ok(())
    }

    #[test]
    fn linked_manifest_or_lock_is_refused() -> std::io::Result<()> {
        for name in ["Cargo.toml", "Cargo.lock"] {
            let temp = Temp::new(name)?;
            let unit = temp.0.join("unit");
            fs::write(unit.join("src/lib.rs"), "")?;
            if name != "Cargo.toml" {
                fs::write(unit.join("Cargo.toml"), MANIFEST)?;
            }
            let target = temp.0.join(name);
            fs::write(&target, MANIFEST)?;
            symlink(&target, unit.join(name))?;
            assert_eq!(temp.fetch()?, None, "{name}");
            assert_eq!(fs::read_to_string(&target)?, MANIFEST);
        }
        Ok(())
    }

    #[test]
    fn rustc_info_cache_is_not_written_through_a_link() -> std::io::Result<()> {
        let temp = Temp::new("linked-rustc-info")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        let outside = temp.0.join("outside.txt");
        fs::write(&outside, "known text")?;
        fs::create_dir(unit.join("target"))?;
        symlink(&outside, unit.join("target/.rustc_info.json"))?;
        assert_eq!(temp.fetch()?, Some(0));
        assert_eq!(fs::read_to_string(&outside)?, "known text");
        Ok(())
    }

    #[test]
    fn linked_target_is_refused() -> std::io::Result<()> {
        let temp = Temp::new("linked-target")?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("Cargo.toml"), MANIFEST)?;
        fs::write(unit.join("src/lib.rs"), "")?;
        let target = temp.0.join("elsewhere");
        fs::create_dir(&target)?;
        symlink(&target, unit.join("target"))?;
        assert_eq!(temp.fetch()?, None);
        assert_eq!(fs::read_dir(&target)?.count(), 0);
        // Nothing started: cargo would have written a lock file.
        assert!(!unit.join("Cargo.lock").exists());
        Ok(())
    }

    #[test]
    fn broken_manifest_leaves_cargo_error_in_the_log() -> std::io::Result<()> {
        let temp = Temp::new("broken")?;
        fs::write(temp.0.join("unit/Cargo.toml"), "[package\n")?;
        let log = temp.0.join("log.txt");
        assert!(matches!(temp.fetch_logged(&log)?, Some(code) if code != 0));
        let text = fs::read_to_string(&log)?;
        assert!(text.contains("error") && text.contains("Cargo.toml"), "{text}");
        assert!(!text.contains('\u{1b}'), "{text}");
        Ok(())
    }

    #[test]
    fn good_package_leaves_a_log() -> std::io::Result<()> {
        let temp = Temp::new("logged")?;
        fs::write(temp.0.join("unit/Cargo.toml"), MANIFEST)?;
        fs::write(temp.0.join("unit/src/lib.rs"), "")?;
        let log = temp.0.join("log.txt");
        fs::write(&log, "text of an earlier run")?;
        assert_eq!(temp.fetch_logged(&log)?, Some(0));
        assert!(!fs::read_to_string(&log)?.contains("earlier run"));
        Ok(())
    }

    #[test]
    fn linked_log_is_refused() -> std::io::Result<()> {
        let temp = Temp::new("linked-log")?;
        fs::write(temp.0.join("unit/Cargo.toml"), MANIFEST)?;
        fs::write(temp.0.join("unit/src/lib.rs"), "")?;
        let target = temp.0.join("outside.txt");
        fs::write(&target, "known text")?;
        let log = temp.0.join("log.txt");
        symlink(&target, &log)?;
        assert_eq!(temp.fetch_logged(&log)?, None);
        assert_eq!(fs::read_to_string(&target)?, "known text");
        // Nothing started: cargo would have written a lock file.
        assert!(!temp.0.join("unit/Cargo.lock").exists());
        Ok(())
    }

    #[test]
    fn pinned_toolchain_is_installed_and_used_by_cargo() -> std::io::Result<()> {
        let (code, rustup, cargo, _) = Temp::new("pin")?.pinned(Some(PIN), 0)?;
        assert_eq!(code, Some(0));
        assert_eq!(
            rustup,
            "/ toolchain install 1.90.0 --profile minimal --component clippy --no-self-update\n"
        );
        assert_eq!(cargo, "locate-project 1.90.0\nfetch 1.90.0\n");
        Ok(())
    }

    #[test]
    fn failed_install_gives_its_code_and_cargo_is_not_run() -> std::io::Result<()> {
        let (code, rustup, cargo, _) = Temp::new("pin-failed")?.pinned(Some(PIN), 7)?;
        assert_eq!(code, Some(7));
        assert!(!rustup.is_empty());
        assert_eq!(cargo, "");
        Ok(())
    }

    #[test]
    fn refused_pin_fails_with_the_reason_and_runs_nothing() -> std::io::Result<()> {
        let pin = "[toolchain]\nchannel = \"stable\"\npath = \"tools\"\n";
        let (code, rustup, cargo, log) = Temp::new("pin-path")?.pinned(Some(pin), 0)?;
        assert_eq!(code, Some(1));
        assert_eq!((rustup.as_str(), cargo.as_str()), ("", ""));
        assert!(log.contains("path"), "{log}");
        Ok(())
    }

    #[test]
    fn cargo_that_cannot_start_gives_no_result() -> std::io::Result<()> {
        // No `cargo` at all, then a file of that name that cannot be executed.
        for (test, file) in [("no-cargo", None), ("plain-cargo", Some("cargo"))] {
            let temp = Temp::new(test)?;
            let host = temp.only_timeout_on_path()?;
            if let Some(name) = file {
                fs::write(temp.0.join("bin").join(name), "#!/bin/sh\nexit 0\n")?;
            }
            let code = Prepare::CargoFetch.run(&temp.0.join("unit"), &host, 60);
            assert_eq!(code, None, "{test}");
        }
        Ok(())
    }

    #[test]
    fn failing_cargo_keeps_its_code() -> std::io::Result<()> {
        let temp = Temp::new("cargo-101")?;
        let host = temp.only_timeout_on_path()?;
        fake(&temp.0.join("bin/cargo"), "exit 101")?;
        assert_eq!(Prepare::CargoFetch.run(&temp.0.join("unit"), &host, 60), Some(101));
        Ok(())
    }

    #[test]
    fn pin_without_rustup_gives_no_result_and_cargo_is_not_run() -> std::io::Result<()> {
        let temp = Temp::new("no-rustup")?;
        let host = temp.only_timeout_on_path()?;
        fs::write(temp.0.join("unit/rust-toolchain.toml"), PIN)?;
        fake(&temp.0.join("bin/cargo"), ": > \"$HOME/cargo.txt\"")?;
        assert_eq!(Prepare::CargoFetch.run(&temp.0.join("unit"), &host, 60), None);
        assert!(!temp.0.join("cargo.txt").exists());
        Ok(())
    }

    #[test]
    fn one_time_limit_covers_all_the_commands() -> std::io::Result<()> {
        let temp = Temp::new("one-limit")?;
        let host = temp.only_timeout_on_path()?;
        let unit = temp.0.join("unit");
        fs::write(unit.join("rust-toolchain.toml"), PIN)?;
        fake(&temp.0.join("bin/rustup"), "/bin/sleep 2")?;
        let cargo = "[ \"$1\" != locate-project ] || \\\n\
                     { echo run >> \"$HOME/cargo.txt\"; /bin/sleep 2; echo \"$HOME/unit/Cargo.toml\"; }";
        fake(&temp.0.join("bin/cargo"), cargo)?;
        // Each command alone fits in 3 s; the two sleeps together do not.
        assert_eq!(Prepare::CargoFetch.run(&unit, &host, 3), None);
        assert_eq!(fs::read_to_string(temp.0.join("cargo.txt"))?, "run\n");
        assert_eq!(Prepare::CargoFetch.run(&unit, &host, 60), Some(0));
        Ok(())
    }

    #[test]
    fn without_a_pin_rustup_is_not_run() -> std::io::Result<()> {
        let (code, rustup, cargo, _) = Temp::new("no-pin")?.pinned(None, 0)?;
        assert_eq!(code, Some(0));
        assert_eq!(rustup, "");
        assert_eq!(cargo, "locate-project unset\nfetch unset\n");
        Ok(())
    }
}
