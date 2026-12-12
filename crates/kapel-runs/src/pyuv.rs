//! Gate dependencies of a Python project: `uv sync` of prebuilt packages into the project store (R-077, R-110).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use crate::boundedread;
use crate::envrunners;
use crate::host::Host;
use crate::prepare::isolated;
use crate::pydeps::fingerprint;
use crate::pylock::{self, Slot};
use crate::pylockgiven::note_given;
use crate::pyreqs::beside_pyproject;

/// Written last into the venv: one without it is half made.
const DONE: &str = "done";

/// How much of the end of the log a failure returns.
const TAIL: usize = 4096;

/// The venv with the dependencies of the project in `folder` under `deps`, made if no complete
/// one is there; `Ok(None)` when the project declares none. Only prebuilt packages are taken and
/// the project is not installed, so none of its code runs. A `folder` without a `uv.lock` gets the
/// stored lock of its manifests, which the sync then takes frozen; with none stored the lock the
/// sync resolves is stored. `run` runs one command until the deadline, as `prepare::finish` does.
/// The error is the reason.
pub fn sync(
    folder: &Path,
    deps: &Path,
    host: &Host,
    deadline: Instant,
    mut run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<Option<PathBuf>, String> {
    pylock::drop_outdated(folder, deps)?;
    let Some((venv, _held)) = claim(folder, deps, deadline)? else {
        return Ok(None);
    };
    let cache = deps.join("uv-cache");
    let failed = |error| unmade(&venv, error);
    let slot = Slot::hold(deps, &pylock::key(folder)?, deadline)?;
    let mut stored = slot.read()?;
    // A venv made before the store kept locks has its lock beside it; beside an own lock it is that one.
    let beside_venv = venv.with_extension("uv-lock");
    let older = stored.is_none() && is_done(&venv) && !folder.join(pylock::NAME).exists();
    if older && beside_venv.is_file() && !beside_venv.is_symlink() {
        let lock = boundedread::read(&beside_venv).map_err(failed)?;
        slot.keep(&lock)?;
        stored = Some(lock);
    }
    if let Some(lock) = &stored
        && pylock::give(folder, lock)?
    {
        note_given(folder, deps, lock)?;
    }
    if is_done(&venv) {
        return Ok(Some(venv));
    }
    let output = fresh(&venv)?;
    let locked = folder.join(pylock::NAME).exists();
    let mut command = isolated("uv", host, deadline, Some(&output)).ok_or("no time left for the install")?;
    command
        .args(["--no-config", "sync", "--project"])
        .arg(folder)
        .args(["--no-build", "--no-install-workspace", "--no-python-downloads"])
        .args(["--all-groups", "--all-extras", "--link-mode", "copy"])
        .args(locked.then_some("--frozen"))
        .env("UV_PROJECT_ENVIRONMENT", &venv)
        .env("UV_CACHE_DIR", &cache);
    if let Some(system) = system_python() {
        command.args(["--python", system]);
    }
    step("uv sync", &mut command, deadline, &venv, &mut run)?;
    let resolved = folder.join(pylock::NAME);
    if !locked && resolved.is_file() {
        let lock = boundedread::read(&resolved).map_err(failed)?;
        slot.keep(&lock)?;
        note_given(folder, deps, &lock)?;
    }
    let mut beside = beside_pyproject(folder)?;
    beside.extend(envrunners::wanted(deps).iter().map(|name| format!("{name}\n")));
    if !beside.is_empty() {
        let requirements = venv.with_extension("requirements");
        // Removed first and made anew, so that nothing is written through a link.
        let _ = fs::remove_file(&requirements);
        File::create_new(&requirements)
            .and_then(|mut file| file.write_all(beside.as_bytes()))
            .map_err(failed)?;
        let mut install = isolated("uv", host, deadline, Some(&output)).ok_or("no time left for the install")?;
        install
            .args(["--no-config", "pip", "install", "--only-binary", ":all:"])
            .args(["--link-mode", "copy", "--python"])
            .arg(venv.join("bin/python"))
            .arg("-r")
            .arg(&requirements)
            .env("UV_CACHE_DIR", &cache);
        step("uv pip install", &mut install, deadline, &venv, &mut run)?;
    }
    fs::create_dir_all(&venv).map_err(failed)?;
    done(&venv)?;
    Ok(Some(venv))
}

/// The venv folder of the project in `folder` and the lock on it; `None` when the project
/// declares no dependencies.
pub(crate) fn claim(folder: &Path, deps: &Path, deadline: Instant) -> Result<Option<(PathBuf, File)>, String> {
    // The command runs in `/`: a relative folder would lie elsewhere for it.
    if !folder.is_absolute() || !deps.is_absolute() {
        return Err("the project or deps folder is not an absolute path".to_owned());
    }
    let unread = |error| format!("dependencies not used: {error:?}");
    let runners = envrunners::wanted(deps);
    let print = match fingerprint(folder).map_err(unread)? {
        Some(print) => print,
        None if runners.is_empty() => return Ok(None),
        None => "bare".to_owned(),
    };
    let venv = deps.join(format!(
        "py-{print}{}",
        runners.iter().map(|name| format!("-{name}")).collect::<String>()
    ));
    let lock = venv.with_extension("lock");
    let cache = deps.join("uv-cache");
    let written = [deps, &venv, &lock, &cache];
    if let Some(link) = written.into_iter().find(|path| path.is_symlink()) {
        return Err(format!("{} is a link", link.display()));
    }
    let failed = |error| unmade(&venv, error);
    fs::create_dir_all(deps).map_err(failed)?;
    // Held until return: concurrent gates do not install into one folder.
    let held = File::options().create(true).truncate(false).write(true).open(lock);
    let held = held.map_err(failed)?;
    while held.try_lock().is_err() {
        if Instant::now() >= deadline {
            return Err("no time left: another install holds the lock".to_owned());
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(Some((venv, held)))
}

pub(crate) fn unmade(venv: &Path, error: std::io::Error) -> String {
    format!("cannot prepare {}: {error}", venv.display())
}

pub(crate) fn is_done(venv: &Path) -> bool {
    venv.join(DONE).is_file()
}

pub(crate) fn done(venv: &Path) -> Result<(), String> {
    let made = fs::create_dir_all(venv).and_then(|()| fs::write(venv.join(DONE), ""));
    made.map_err(|error| unmade(venv, error))
}

/// Removes a half-made venv and opens a new log beside it.
pub(crate) fn fresh(venv: &Path) -> Result<File, String> {
    let failed = |error| unmade(venv, error);
    if venv.exists() {
        fs::remove_dir_all(venv).map_err(failed)?;
    }
    // Removed first and made anew, so that nothing is written through a link.
    let log = venv.with_extension("log");
    let _ = fs::remove_file(&log);
    File::create_new(log).map_err(failed)
}

/// The sandbox always shows `/usr`: a venv of its python runs there.
pub(crate) fn system_python() -> Option<&'static str> {
    ["/usr/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|path| fs::canonicalize(path).is_ok_and(|real| real.starts_with("/usr")))
}

/// Runs one command of an install; a failure tells the end of the log.
pub(crate) fn step(
    what: &str,
    command: &mut Command,
    deadline: Instant,
    venv: &Path,
    run: &mut impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<(), String> {
    let output = run(command, deadline).ok_or_else(|| format!("{what} gave no result"))?;
    let status = output.status;
    if status.success() {
        return Ok(());
    }
    let bytes = fs::read(venv.with_extension("log")).map_err(|error| unmade(venv, error))?;
    let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(TAIL)..]);
    Err(format!("{what} failed: {status}\n{tail}"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    /// A fresh folder holding a project folder `unit` with one declared dependency.
    fn temp(test: &str) -> std::io::Result<PathBuf> {
        let root = std::env::temp_dir().join(format!("kapel-pyuv-{}-{test}", std::process::id()));
        fs::create_dir_all(root.join("unit"))?;
        let project = "[project]\nname = \"app\"\nversion = \"1\"\nrequires-python = \">=3.8\"\n\
                       dependencies = [\"demo\"]\n[tool.uv.sources]\n\
                       demo = { path = \"demo-1.0-py3-none-any.whl\" }\n";
        fs::write(root.join("unit/pyproject.toml"), project)?;
        Ok(root)
    }

    fn install(
        root: &Path,
        run: impl FnMut(&mut Command, Instant) -> Option<Output>,
    ) -> Result<Option<PathBuf>, String> {
        let deadline = Instant::now() + Duration::from_secs(120);
        sync(&root.join("unit"), &root.join("deps"), &Host::from_env(), deadline, run)
    }

    /// A fake `uv` exiting with `code`; returns the result and the arguments of each run.
    fn fake(root: &Path, code: i32) -> (Result<Option<PathBuf>, String>, Vec<String>) {
        let mut seen = Vec::new();
        let result = install(root, |command, _| {
            assert_eq!(command.get_current_dir(), Some(Path::new("/")));
            let env = |name| command.get_envs().find(|(key, _)| *key == name)?.1;
            let venv = PathBuf::from(env("UV_PROJECT_ENVIRONMENT")?);
            assert_eq!(env("UV_CACHE_DIR"), Some(root.join("deps/uv-cache").as_os_str()));
            assert!(File::open(venv.with_extension("lock")).ok()?.try_lock().is_err());
            assert!(!venv.exists());
            fs::create_dir_all(&venv).ok()?;
            fs::write(venv.with_extension("log"), "demo has no wheel").ok()?;
            let args: Vec<_> = command.get_args().skip(3).map(|arg| arg.to_string_lossy()).collect();
            seen.push(args.join(" "));
            Some(Output {
                status: ExitStatus::from_raw(code << 8),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        (result, seen)
    }

    #[test]
    fn a_failure_tells_the_log_and_the_venv_is_made_again_once() -> std::io::Result<()> {
        let root = temp("fake")?;
        let (result, seen) = fake(&root, 1);
        assert!(result.is_err_and(|reason| reason.contains("demo has no wheel")));
        let expected = format!(
            "uv --no-config sync --project {} --no-build --no-install-workspace \
             --no-python-downloads --all-groups --all-extras --link-mode copy",
            root.join("unit").display()
        );
        assert!(seen[0].starts_with(&expected) && !seen[0].contains("--frozen"));
        // Same project, same venv path: the half-made venv is removed first.
        let (result, seen) = fake(&root, 0);
        assert!(matches!(result, Ok(Some(_))) && seen.len() == 1);
        fs::write(root.join("unit/uv.lock"), "")?;
        let (result, seen) = fake(&root, 0);
        assert!(seen[0].starts_with(&format!("{expected} --frozen")));
        assert_eq!(fake(&root, 0), (result, Vec::new()));
        fs::remove_dir_all(root)
    }

    #[test]
    fn declared_test_deps_are_installed_after_the_sync() -> std::io::Result<()> {
        let root = temp("beside")?;
        fs::write(root.join("unit/tox.ini"), "[testenv]\ndeps = pytest\n")?;
        let mut seen = Vec::new();
        let result = install(&root, |command, _| {
            let args: Vec<_> = command.get_args().skip(3).map(|arg| arg.to_string_lossy()).collect();
            seen.push(args.join(" "));
            Some(Output {
                status: ExitStatus::from_raw(0),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        let venv = result.map_err(std::io::Error::other)?.unwrap_or_default();
        let list = venv.with_extension("requirements");
        let pip = format!(
            "uv --no-config pip install --only-binary :all: --link-mode copy --python {} -r {}",
            venv.join("bin/python").display(),
            list.display()
        );
        assert!(seen.len() == 2 && seen[0].starts_with("uv --no-config sync") && seen[1] == pip);
        assert_eq!(fs::read_to_string(list)?, "pytest \n");
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_wanted_runner_goes_into_the_extra_install_and_the_name() -> std::io::Result<()> {
        let root = temp("runner")?;
        let plain = install(&root, |_, _| None).unwrap_or_default().unwrap_or_default();
        envrunners::want(&root.join("deps"), "pytest").map_err(std::io::Error::other)?;
        let mut seen = Vec::new();
        let result = install(&root, |command, _| {
            seen.push(
                command
                    .get_args()
                    .map(|arg| arg.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join(" "),
            );
            Some(Output {
                status: ExitStatus::from_raw(0),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        let venv = result.map_err(std::io::Error::other)?.unwrap_or_default();
        assert_ne!(venv, plain);
        assert!(seen.len() == 2 && seen[1].contains("pip install"));
        assert_eq!(fs::read_to_string(venv.with_extension("requirements"))?, "pytest\n");
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_second_folder_without_a_lock_gets_it_from_the_cache() -> std::io::Result<()> {
        let root = temp("kept")?;
        let other = root.join("other");
        fs::create_dir_all(&other)?;
        fs::copy(root.join("unit/pyproject.toml"), other.join("pyproject.toml"))?;
        let first = install(&root, |_, _| {
            fs::write(root.join("unit/uv.lock"), "resolved").ok()?;
            Some(Output {
                status: ExitStatus::from_raw(0),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        let deadline = Instant::now() + Duration::from_secs(120);
        let host = Host::from_env();
        let second = sync(&other, &root.join("deps"), &host, deadline, |_, _| None);
        assert!(matches!(first, Ok(Some(_))));
        assert_eq!(second, first);
        assert_eq!(fs::read_to_string(other.join("uv.lock"))?, "resolved");
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_stored_lock_is_given_frozen_and_replaced_after_the_manifests_change() -> std::io::Result<()> {
        let root = temp("stored")?;
        let other = root.join("other");
        fs::create_dir_all(&other)?;
        let project = fs::read_to_string(root.join("unit/pyproject.toml"))?;
        fs::write(other.join("pyproject.toml"), &project)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let synced = |folder: &Path, resolved: &str| {
            let mut frozen = Vec::new();
            let run = |command: &mut Command, _| {
                frozen.push(command.get_args().any(|arg| arg == "--frozen"));
                File::create_new(folder.join("uv.lock"))
                    .and_then(|mut file| file.write_all(resolved.as_bytes()))
                    .ok();
                Some(Output {
                    status: ExitStatus::from_raw(0),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                })
            };
            let result = sync(folder, &root.join("deps"), &Host::from_env(), deadline, run);
            let lock = fs::read_to_string(folder.join("uv.lock")).unwrap_or_default();
            (result.map(|venv| venv.is_some()), frozen.first().copied(), lock)
        };
        let first = synced(&root.join("unit"), "first");
        assert_eq!(first, (Ok(true), Some(false), "first".to_owned()));
        envrunners::want(&root.join("deps"), "pytest").map_err(std::io::Error::other)?;
        let again = synced(&other, "unused");
        assert_eq!(again, (Ok(true), Some(true), "first".to_owned()));
        fs::write(other.join("pyproject.toml"), project.replace("\"app\"", "\"new\""))?;
        let changed = synced(&other, "second");
        assert_eq!(changed, (Ok(true), Some(false), "second".to_owned()));
        fs::write(other.join("uv.lock"), "own")?;
        assert_eq!(synced(&other, "unused").2, "own");
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_committed_lock_equal_to_a_stored_one_survives_a_requirements_change() -> std::io::Result<()> {
        let root = temp("equal")?;
        fs::write(root.join("unit/uv.lock"), "same")?;
        let print = pylock::key(&root.join("unit")).map_err(std::io::Error::other)?;
        let soon = Instant::now() + Duration::from_secs(60);
        let slot = Slot::hold(&root.join("deps"), &print, soon).map_err(std::io::Error::other)?;
        slot.keep(b"same").map_err(std::io::Error::other)?;
        drop(slot);
        fs::write(root.join("unit/requirements.txt"), "# changed\n")?;
        assert!(fake(&root, 0).0.is_ok());
        assert_eq!(fs::read_to_string(root.join("unit/uv.lock"))?, "same");
        fs::remove_dir_all(root)
    }

    #[test]
    fn the_own_lock_beside_an_older_venv_is_not_dropped_after_a_change() -> std::io::Result<()> {
        let root = temp("older")?;
        fs::write(root.join("unit/uv.lock"), "own")?;
        let venv = fake(&root, 0).0.map_err(std::io::Error::other)?.unwrap_or_default();
        fs::write(venv.with_extension("uv-lock"), "own")?;
        assert!(fake(&root, 0).0.is_ok());
        fs::write(root.join("unit/tox.ini"), "[tox]\n")?;
        assert!(fake(&root, 0).0.is_ok());
        assert_eq!(fs::read_to_string(root.join("unit/uv.lock"))?, "own");
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_link_at_any_written_path_is_refused_before_uv_runs() -> std::io::Result<()> {
        let root = temp("link")?;
        let print = fingerprint(&root.join("unit")).ok().flatten().unwrap_or_default();
        let venv = format!("deps/py-{print}");
        let lock = format!("{venv}.lock");
        let aside = root.join("aside");
        fs::create_dir_all(&aside)?;
        for name in ["deps", &venv, &lock, "deps/uv-cache"] {
            let link = root.join(name);
            fs::create_dir_all(link.parent().unwrap_or(&root))?;
            std::os::unix::fs::symlink(&aside, &link)?;
            let (result, seen) = fake(&root, 0);
            assert_eq!(result, Err(format!("{} is a link", link.display())));
            assert!(seen.is_empty() && fs::read_dir(&aside)?.next().is_none());
            fs::remove_file(link)?;
        }
        fs::remove_dir_all(root)
    }

    #[test]
    fn the_real_uv_installs_a_local_wheel() -> std::io::Result<()> {
        let mut host = Host::from_env();
        let mut folders: Vec<_> = std::env::split_paths(&host.path).collect();
        folders.push(host.home.join(".local/bin"));
        if !folders.iter().any(|folder| folder.join("uv").is_file()) {
            eprintln!("skipped: no uv on the path or in ~/.local/bin");
            return Ok(());
        }
        host.path = std::env::join_paths(folders).map_err(std::io::Error::other)?;
        let root = temp("real")?;
        let wheel = r#"
import sys, zipfile
info = "demo-1.0.dist-info/"
files = {
    "demo/__init__.py": "",
    info + "METADATA": "Metadata-Version: 2.1\nName: demo\nVersion: 1.0\n",
    info + "WHEEL": "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
}
files[info + "RECORD"] = "".join(name + ",,\n" for name in [*files, info + "RECORD"])
with zipfile.ZipFile(sys.argv[1], "w") as wheel:
    for name, text in files.items():
        wheel.writestr(name, text)
"#;
        let made = Command::new("python3")
            .args(["-I", "-c", wheel])
            .arg(root.join("unit/demo-1.0-py3-none-any.whl"))
            .status()?;
        assert!(made.success());
        let deadline = Instant::now() + Duration::from_secs(120);
        let run = |command: &mut Command, _| command.output().ok();
        let result = sync(&root.join("unit"), &root.join("deps"), &host, deadline, run);
        let venv = result.map_err(std::io::Error::other)?.unwrap_or_default();
        let installed = fs::read_dir(venv.join("lib"))?
            .flatten()
            .any(|python| python.path().join("site-packages/demo/__init__.py").is_file());
        assert!(installed && venv.join(DONE).is_file());
        fs::remove_dir_all(root)
    }
}
