//! The uv lock and requirement list of a project, given to a gate folder of an ssh device before its install (R-077, R-110).

use std::ffi::OsStr;
use std::time::{Duration, Instant};

use kapel_device::sshrun;
use kapel_device::{linux_script, quote_sh};
use kapel_runs::host::Host;
use kapel_runs::pylock::{self, Locked};
use kapel_runs::store::ProjectStore;

use crate::devlife::noted;
use crate::remoteclone::RemoteRepo;
use crate::remotemanifests::{Declared, Manifest, given_record, record_functions};

/// How long making the lock and its list may take.
const MAKE_LIMIT: Duration = Duration::from_secs(600);

/// How long sending one of them to the device may take.
const SEND_LIMIT: Duration = Duration::from_secs(120);

/// Writes the project's lock into a gate `folder` that has none and its requirement list beside
/// `venv`, where the install takes it. When that cannot be done the install goes on without them
/// and one line on standard error says why.
pub(crate) fn give(remote: &RemoteRepo, folder: &str, venv: &str, declared: &Declared) {
    if let Some(why) = give_with(remote, folder, venv, declared, &Host::from_env()) {
        let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
        eprintln!("kapel: no lock file for the dependencies in {folder:?}: {why}");
    }
}

/// [`give`] with the host of the core; why there is no lock, if there is none.
fn give_with(remote: &RemoteRepo, folder: &str, venv: &str, declared: &Declared, host: &Host) -> Option<String> {
    if declared.is_empty() {
        return None;
    }
    let files = &declared.files;
    // Without a pyproject the install never takes a list.
    if !files.iter().any(|(name, _)| name == "pyproject.toml") {
        return Some("there is no project table".to_owned());
    }
    let own = files.iter().any(|(name, _)| name == pylock::NAME);
    let given = make(remote, files, host).and_then(|made| {
        if !own {
            send_lock(remote, folder, &made.lock)?;
        }
        Ok(made.list)
    });
    let (list, why) = match given {
        Ok(list) => (list, None),
        Err(why) => (String::new(), Some(why)),
    };
    // Sent even when empty: a list of earlier manifests must not stay.
    let cache = quote_sh(&format!("{venv}-cache"));
    let script = format!(
        r#"C={cache}; test -L "$C" && exit 1; mkdir -p "$C" && rm -f "$C/locked" && set -C && cat > "$C/locked""#
    );
    let sent = send(remote, &script, list.as_bytes());
    why.or(sent.err())
}

fn make(remote: &RemoteRepo, files: &[Manifest], host: &Host) -> Result<Locked, String> {
    let store = ProjectStore::new(&host.data_home, OsStr::new(&remote.project)).ok_or("there is no project store")?;
    let failed = |error: std::io::Error| format!("the project store cannot be used: {error}");
    let _in_use = store.lock_in_use().map_err(failed)?;
    store.create().map_err(failed)?;
    let deps = store.root().join("deps");
    if files.iter().any(|(name, _)| name == pylock::NAME) {
        pylock::judge(files, &deps, host, Instant::now() + MAKE_LIMIT);
    }
    pylock::locked(files, &deps, host, Instant::now() + MAKE_LIMIT)
}

fn send_lock(remote: &RemoteRepo, folder: &str, lock: &[u8]) -> Result<(), String> {
    let record = given_record(remote, folder);
    let cache = record.rsplit_once('/').map_or("", |(cache, _)| cache);
    let script = format!(
        r#"{}cd {} || exit 1; F={}; C={}; G={}; test -L "$F" && exit 1; test -e "$F" && exit 0; test -L "$C" && exit 1; mkdir -p "$C" && rm -f "$G" || exit 1; set -C; cat > "$F" && given "$F" > "$G""#,
        record_functions(),
        quote_sh(folder),
        quote_sh(&format!("{folder}/{}", pylock::NAME)),
        quote_sh(cache),
        quote_sh(&record)
    );
    send(remote, &script, lock)
}

/// Runs `script` on the device with `input` on its standard input.
fn send(remote: &RemoteRepo, script: &str, input: &[u8]) -> Result<(), String> {
    let done = noted(
        &remote.device.id,
        sshrun::run(&remote.device.target, &linux_script(script), input, SEND_LIMIT),
    )
    .map_err(|error| error.to_string())?;
    (done.code == 0)
        .then_some(())
        .ok_or_else(|| "the device did not take the file".to_owned())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::remotedeps::script_for;
    use crate::remotemanifests::{Unread, read_declared};
    use kapel_device::sshconfig::SshDevice;
    use kapel_device::{DeviceId, Kind, Os, SshTarget};
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const PROJECT: &str = "[project]\nname = \"app\"\nversion = \"1\"\ndependencies = [\"demo>=1\"]\n";

    fn program(path: &Path, body: &str) {
        fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A device whose commands find only the plain tools, never a `uv`, and whose interpreter
    /// records what pip is given; and a core whose stand-in `uv` locks and exports one package.
    struct Bench {
        dir: PathBuf,
        remote: RemoteRepo,
        host: Host,
    }

    impl Bench {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("kapel-remotelock-{}-{name}", std::process::id()));
            for folder in ["devbin", "corebin", "home"] {
                fs::create_dir_all(dir.join(folder)).unwrap();
            }
            for tool in [
                "sh",
                "cat",
                "sha256sum",
                "stat",
                "timeout",
                "rm",
                "mkdir",
                "touch",
                "cp",
                "grep",
                "sed",
                "wc",
            ] {
                let found = ["/usr/bin", "/bin"]
                    .iter()
                    .map(|at| Path::new(at).join(tool))
                    .find(|path| path.exists());
                symlink(found.unwrap(), dir.join("devbin").join(tool)).unwrap();
            }
            let at = dir.display();
            program(
                &dir.join("ssh"),
                &format!("for last; do :; done\nHOME='{at}/home' PATH='{at}/devbin' exec sh -c \"$last\""),
            );
            program(
                &dir.join("python"),
                &format!(
                    "if [ \"$3\" = venv ]; then mkdir -p \"$4/bin\"; cp \"$0\" \"$4/bin/python\"; exit; fi\n\
                     printf '[%s]' \"$@\" >> '{at}/pip'; echo >> '{at}/pip'\n\
                     while [ $# -gt 1 ]; do [ \"$1\" = -r ] && cat \"$2\" >> '{at}/got'; shift; done"
                ),
            );
            program(
                &dir.join("corebin/uv"),
                &format!(
                    "echo \"$2\" >> '{at}/uv'\ncase \"$2\" in lock) printf '[[package]]\\nname = \"demo\"\\nversion = \"1.0\"\\nsource = {{ registry = \"x\" }}\\n' > \"$4/uv.lock\";;\n\
                     export) while [ $# -gt 1 ]; do [ \"$1\" = --output-file ] && echo demo==1.0 > \"$2\"; shift; done;; esac"
                ),
            );
            let path = format!("{at}/corebin:/usr/bin:/bin");
            let host = Host::from_vars(|name| match name {
                "PATH" => Some(path.clone().into()),
                "HOME" => Some(dir.join("home").into()),
                "XDG_DATA_HOME" => Some(dir.join("data").into()),
                _ => None,
            });
            let target = SshTarget::new("builder", "host.example", dir.join("key"), None).unwrap();
            let device = SshDevice {
                id: DeviceId::new("dev-a").unwrap(),
                target: target.with_program(dir.join("ssh").to_str().unwrap()),
                root: dir.to_str().unwrap().into(),
                projects: vec!["proj-a".into()],
                env_version: "0.1".into(),
                kind: Kind::Own,
                limiter: vec![],
                busy_code: 78,
            };
            let remote = RemoteRepo {
                device,
                os: Os::Linux,
                project: "proj-a".into(),
            };
            Self { dir, remote, host }
        }

        fn folder(&self, name: &str, files: &[(&str, &str)]) -> String {
            let folder = self.dir.join(name);
            fs::create_dir_all(&folder).unwrap();
            for (file, text) in files {
                fs::write(folder.join(file), text).unwrap();
            }
            folder.display().to_string()
        }

        fn venv(&self) -> String {
            self.dir.join("deps/gate").display().to_string()
        }

        /// The calls of the gate's prepare: the lock and list are given, then the install runs.
        fn prepare(&self, folder: &str) -> Option<String> {
            let declared = read_declared(&self.remote, folder).unwrap();
            let why = give_with(&self.remote, folder, &self.venv(), &declared, &self.host);
            let python = self.dir.join("python").display().to_string();
            let script = script_for(folder, &self.venv(), &python, &["pytest"], &declared);
            let done = sshrun::run(&self.remote.device.target, &linux_script(&script), b"", SEND_LIMIT).unwrap();
            assert_eq!(done.code, 0, "{}", done.stderr);
            why
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.dir.join(name)).unwrap_or_default()
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.dir));
        }
    }

    fn audit(bench: &Bench, folder: &str) -> String {
        let script = include_str!("../../../templates/default-system/checks/dependency_audit.sh");
        fs::write(bench.dir.join("advisories"), "other|1.0|high|X-1\n").unwrap();
        let done = Command::new("bash")
            .args(["-c", script])
            .current_dir(folder)
            .env("KAPEL_ADVISORY_LIST", bench.dir.join("advisories"))
            .env("GIT_CEILING_DIRECTORIES", &bench.dir)
            .env_remove("KAPEL_TOOL_REPORT")
            .env_remove("KAPEL_SETTING_DEPENDENCY_AUDIT")
            .output()
            .unwrap();
        String::from_utf8_lossy(&done.stdout).into_owned()
    }

    #[test]
    fn a_fresh_gate_folder_on_a_device_without_uv_gets_the_lock_beside_a_reused_environment() {
        let bench = Bench::new("live");
        let first = bench.folder(
            "one",
            &[("pyproject.toml", PROJECT), ("requirements.txt", "extra==2\n")],
        );
        assert_eq!(bench.prepare(&first), None);
        let pip = bench.read("pip");
        let runs: Vec<_> = pip.lines().collect();
        assert_eq!(runs.len(), 2, "{pip}");
        assert!(
            runs[0].ends_with(&format!("[-r][{}-cache/locked]", bench.venv())),
            "{pip}"
        );
        assert!(
            runs[1].contains("-cache/requirements]") && runs[1].ends_with("[pytest]"),
            "{pip}"
        );
        let got = bench.read("got");
        assert_eq!(got, "demo==1.0 \nextra==2 \n");
        fs::remove_file(bench.dir.join("pip")).unwrap();
        let second = bench.folder(
            "two",
            &[("pyproject.toml", PROJECT), ("requirements.txt", "extra==2\n")],
        );
        assert_eq!(bench.prepare(&second), None);
        assert_eq!(bench.read("pip"), "");
        assert!(bench.read("two/uv.lock").contains("name = \"demo\""));
        assert_eq!(bench.read("uv"), "lock\nexport\nexport\n");
        let audited = audit(&bench, &second);
        assert!(audited.ends_with("note: 2 packages checked\n"), "{audited}");
    }

    #[test]
    fn an_environment_made_without_the_lock_is_made_again_once_and_a_lost_list_does_not_stay() {
        let mut bench = Bench::new("rebuilt");
        let uv = bench.host.path.clone();
        bench.host.path = "/nowhere".into();
        let folder = bench.folder("unit", &[("pyproject.toml", PROJECT)]);
        assert_eq!(bench.prepare(&folder).as_deref(), Some("there is no uv on this device"));
        assert!(bench.read("pip").contains("-cache/requirements]") && !bench.dir.join("unit/uv.lock").exists());
        assert_eq!(bench.read("got"), "demo>=1 \n");
        bench.host.path = uv.clone();
        for expected in [1, 0] {
            fs::remove_file(bench.dir.join("pip")).ok();
            assert_eq!(bench.prepare(&folder), None);
            let pip = bench.read("pip");
            assert_eq!(pip.matches("-cache/locked]").count(), expected, "{pip}");
        }
        bench.host.path = "/nowhere".into();
        fs::remove_file(bench.dir.join("unit/uv.lock")).unwrap();
        fs::remove_file(bench.dir.join("got")).unwrap();
        assert!(bench.prepare(&folder).is_some());
        assert_eq!(bench.read("got"), "demo>=1 \n");
    }

    #[test]
    fn a_link_or_a_large_file_on_the_device_is_refused_by_name_and_no_list_is_given() {
        let bench = Bench::new("link");
        let folder = bench.folder("unit", &[("pyproject.toml", PROJECT)]);
        let refused = || match read_declared(&bench.remote, &folder) {
            Err(Unread::Refused(why)) => why,
            other => format!("{other:?}"),
        };
        symlink(bench.dir.join("aside"), bench.dir.join("unit/uv.lock")).unwrap();
        assert_eq!(refused(), "uv.lock is a link");
        fs::remove_file(bench.dir.join("unit/uv.lock")).unwrap();
        let large = " ".repeat((4 << 20) + 1);
        fs::write(bench.dir.join("unit/requirements.txt"), large).unwrap();
        assert_eq!(refused(), "requirements.txt is larger than 4 MiB");
        assert!(!bench.dir.join("aside").exists() && !bench.dir.join("deps").exists());
    }

    fn git(folder: &str, args: &[&str]) {
        let status = Command::new("git").arg("-C").arg(folder).args(args).status().unwrap();
        assert!(status.success(), "{args:?}");
    }

    #[test]
    fn a_reused_folder_gets_its_given_lock_replaced_and_a_tracked_one_stays() {
        let bench = Bench::new("reused");
        symlink("/usr/bin/git", bench.dir.join("devbin/git")).unwrap();
        let folder = bench.folder("unit", &[("pyproject.toml", PROJECT)]);
        assert_eq!(bench.prepare(&folder), None);
        let lock = bench.dir.join("unit/uv.lock");
        let given = fs::read_to_string(&lock).unwrap();
        fs::write(
            bench.dir.join("unit/pyproject.toml"),
            PROJECT.replace("demo>=1", "demo>=2"),
        )
        .unwrap();
        let resolved = fs::read_to_string(bench.dir.join("corebin/uv")).unwrap();
        fs::write(
            bench.dir.join("corebin/uv"),
            resolved.replace(r#"version = "1.0""#, r#"version = "2.0""#),
        )
        .unwrap();
        assert_eq!(bench.prepare(&folder), None);
        let replaced = fs::read_to_string(&lock).unwrap();
        assert_ne!(replaced, given);
        git(&folder, &["init", "-q"]);
        git(&folder, &["add", "uv.lock"]);
        fs::write(bench.dir.join("unit/requirements.txt"), "extra==2\n").unwrap();
        fs::remove_file(bench.dir.join("uv")).unwrap();
        assert_eq!(bench.prepare(&folder), None);
        assert_eq!(fs::read_to_string(&lock).unwrap(), replaced);
        assert_eq!(bench.read("uv"), "lock\nexport\n");
    }

    #[test]
    fn a_current_given_lock_stays_and_one_written_again_is_never_removed() {
        use std::os::unix::fs::MetadataExt;
        let bench = Bench::new("own");
        let folder = bench.folder("unit", &[("pyproject.toml", PROJECT)]);
        let lock = bench.dir.join("unit/uv.lock");
        let file = || {
            let written = fs::metadata(&lock).unwrap();
            (written.ino(), written.mtime(), written.mtime_nsec())
        };
        assert_eq!(bench.prepare(&folder), None);
        let given = (file(), fs::read(&lock).unwrap());
        assert_eq!(bench.prepare(&folder), None);
        assert_eq!(file(), given.0);
        fs::write(bench.dir.join("unit/new"), &given.1).unwrap();
        fs::rename(bench.dir.join("unit/new"), &lock).unwrap();
        let agents = file();
        let changed = PROJECT.replace("demo>=1", "demo>=2");
        fs::write(bench.dir.join("unit/pyproject.toml"), changed).unwrap();
        assert_eq!(bench.prepare(&folder), None);
        assert_eq!((file(), fs::read(&lock).unwrap()), (agents, given.1));
    }

    #[test]
    fn a_project_without_a_pyproject_says_why_and_one_declaring_nothing_is_left_alone() {
        let bench = Bench::new("bare");
        let listed = bench.folder("listed", &[("requirements.txt", "demo==1\n")]);
        let declared = read_declared(&bench.remote, &listed).unwrap();
        let why = give_with(&bench.remote, &listed, &bench.venv(), &declared, &bench.host);
        assert_eq!(why.as_deref(), Some("there is no project table"));
        let empty = bench.folder("empty", &[]);
        assert_eq!(
            give_with(&bench.remote, &empty, &bench.venv(), &Declared::default(), &bench.host),
            None
        );
        assert!(!bench.dir.join("deps").exists() && !bench.dir.join("data").exists());
    }
}
