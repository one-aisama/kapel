//! Gate dependencies of a Python project: `uv sync` of prebuilt packages into the project store (R-077, R-110).

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, Instant};

use crate::host::Host;
use crate::prepare::isolated;
use crate::pydeps::fingerprint;

/// Written last into the venv: one without it is half made.
const DONE: &str = "done";

/// How much of the end of the log a failure returns.
const TAIL: usize = 4096;

/// The venv with the dependencies of the project in `folder` under `deps`, made if no complete
/// one is there; `Ok(None)` when the project declares none. Only prebuilt packages are taken and
/// the project is not installed, so none of its code runs. The `uv.lock` of the install is kept
/// beside the venv and written into a `folder` that has none. `run` runs one command until the
/// deadline, as `prepare::finish` does. The error is the reason.
pub fn sync(
    folder: &Path,
    deps: &Path,
    host: &Host,
    deadline: Instant,
    mut run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<Option<PathBuf>, String> {
    // The command runs in `/`: a relative folder would lie elsewhere for it.
    if !folder.is_absolute() || !deps.is_absolute() {
        return Err("the project or deps folder is not an absolute path".to_owned());
    }
    let unread = |error| format!("dependencies not used: {error:?}");
    let Some(print) = fingerprint(folder).map_err(unread)? else {
        return Ok(None);
    };
    let venv = deps.join(format!("py-{print}"));
    let [lock, log] = ["lock", "log"].map(|end| venv.with_extension(end));
    let cache = deps.join("uv-cache");
    let kept = venv.with_extension("uv-lock");
    let written = [deps, &venv, &lock, &kept, &cache];
    if let Some(link) = written.into_iter().find(|path| path.is_symlink()) {
        return Err(format!("{} is a link", link.display()));
    }
    let failed = |error: std::io::Error| format!("cannot prepare {}: {error}", venv.display());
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
    if venv.join(DONE).is_file() {
        match fs::read(&kept) {
            // `create_new` writes neither over a file nor through a link.
            Ok(bytes) => match File::create_new(folder.join("uv.lock")) {
                Ok(mut file) => file.write_all(&bytes).map_err(failed)?,
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(failed(error)),
            },
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(failed(error)),
        }
        return Ok(Some(venv));
    }
    if venv.exists() {
        fs::remove_dir_all(&venv).map_err(failed)?;
    }
    // Removed first and made anew, so that nothing is written through a link.
    let _ = fs::remove_file(&log);
    let output = File::create_new(&log).map_err(failed)?;
    let mut command = isolated("uv", host, deadline, Some(&output)).ok_or("no time left for the install")?;
    command
        .args(["--no-config", "sync", "--project"])
        .arg(folder)
        .args(["--no-build", "--no-install-workspace", "--no-python-downloads"])
        .args(["--all-groups", "--all-extras", "--link-mode", "copy"])
        .args(folder.join("uv.lock").exists().then_some("--frozen"))
        .env("UV_PROJECT_ENVIRONMENT", &venv)
        .env("UV_CACHE_DIR", cache);
    // The sandbox always shows `/usr`: a venv of its python runs there.
    let system = ["/usr/bin/python3", "/usr/local/bin/python3"]
        .into_iter()
        .find(|path| fs::canonicalize(path).is_ok_and(|real| real.starts_with("/usr")));
    if let Some(system) = system {
        command.args(["--python", system]);
    }
    let status = run(&mut command, deadline).ok_or("uv gave no result")?.status;
    if !status.success() {
        let bytes = fs::read(&log).map_err(failed)?;
        let tail = String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(TAIL)..]);
        return Err(format!("uv sync failed: {status}\n{tail}"));
    }
    fs::create_dir_all(&venv).map_err(failed)?;
    let _ = fs::remove_file(&kept);
    let resolved = folder.join("uv.lock");
    if resolved.is_file() {
        fs::copy(resolved, &kept).map_err(failed)?;
    }
    fs::write(venv.join(DONE), "").map_err(failed)?;
    Ok(Some(venv))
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
