//! Gate dependencies of a Python project: `uv sync` of prebuilt packages into the project store (R-077, R-110).

use std::fs::{self, File};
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
/// the project is not installed, so none of its code runs. `run` runs one command until the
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
    if let Some(link) = [deps, &venv, &lock, &cache].into_iter().find(|path| path.is_symlink()) {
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
}
