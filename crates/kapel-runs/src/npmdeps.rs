//! Gate dependencies: the `node_modules` of a project, installed into its store (R-077, R-110).

use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::host::Host;
use crate::prepare::isolated;

/// How much of the end of npm's log a failure reports.
const TAIL: usize = 4000;

/// The `node_modules` of the `package.json` in `folder`, installed under `deps_dir` if no
/// complete copy is there; `None` when it declares no dependencies. npm runs in the copy,
/// which is also its home, so no `.npmrc` of the project or of the user is read. `run` runs
/// one command until the deadline, as `prepare::finish` does. The error is the reason.
pub fn install_deps(
    folder: &Path,
    deps_dir: &Path,
    host: &Host,
    deadline: Instant,
    mut run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<Option<PathBuf>, String> {
    let Some(manifest) = read(&folder.join("package.json"))? else {
        return Ok(None);
    };
    let json: serde_json::Value =
        serde_json::from_slice(&manifest).map_err(|error| format!("package.json is not JSON: {error}"))?;
    let declares = |key: &str| json[key].as_object().is_some_and(|names| !names.is_empty());
    if !declares("dependencies") && !declares("devDependencies") {
        return Ok(None);
    }
    let lock = read(&folder.join("package-lock.json"))?;
    if !deps_dir.is_absolute() {
        return Err("the dependencies folder is not an absolute path".to_owned());
    }
    let name = format!("node-{}", fingerprint(&manifest, lock.as_deref()));
    let copy = deps_dir.join(&name);
    let guard = deps_dir.join(format!("{name}.lock"));
    let log = deps_dir.join(format!("{name}.log"));
    if let Some(link) = [deps_dir, &copy, &guard].into_iter().find(|path| path.is_symlink()) {
        return Err(format!("{} is a link", link.display()));
    }
    let failed = |error| format!("cannot prepare {}: {error}", copy.display());
    fs::create_dir_all(deps_dir).map_err(failed)?;
    // Held until the return: two gates must not fill one folder at the same time.
    let held = File::options().create(true).append(true).open(&guard).map_err(failed)?;
    held.lock().map_err(failed)?;
    let modules = copy.join("node_modules");
    let done = copy.join("done");
    if done.is_file() {
        return Ok(Some(modules));
    }
    if copy.exists() {
        fs::remove_dir_all(&copy).map_err(failed)?;
    }
    fs::create_dir(&copy).map_err(failed)?;
    fs::write(copy.join("package.json"), &manifest).map_err(failed)?;
    if let Some(lock) = &lock {
        fs::write(copy.join("package-lock.json"), lock).map_err(failed)?;
    }
    // Removed first and made new, so that a link in its place is not written through.
    let _ = fs::remove_file(&log);
    let output_file = File::create_new(&log).map_err(failed)?;

    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let verb = if lock.is_some() { "ci" } else { "install" };
    let mut command = isolated(npm, host, deadline, Some(&output_file)).ok_or("no time left for the install")?;
    command
        .args([verb, "--ignore-scripts", "--no-audit", "--no-fund"])
        .args(["--allow-git=none", "--allow-directory=none"])
        .current_dir(&copy)
        .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &copy);
    let output = run(&mut command, deadline).ok_or("npm gave no result")?;
    if !output.status.success() {
        let text = fs::read(&log).unwrap_or_default();
        let tail = String::from_utf8_lossy(&text[text.len().saturating_sub(TAIL)..]);
        return Err(format!("npm {verb} failed: {}\n{tail}", output.status));
    }
    fs::write(done, "").map_err(failed)?;
    Ok(Some(modules))
}

/// The bytes of the regular file at `path`; `None` if nothing is there, a link is refused.
fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => fs::read(path).map(Some).map_err(|error| error.to_string()),
        _ => Err(format!("{} is a link or not a readable file", path.display())),
    }
}

/// SHA-256 of the manifest and the lock, with the manifest's length: stable across Rust versions.
fn fingerprint(manifest: &[u8], lock: Option<&[u8]>) -> String {
    let mut all = Sha256::new();
    all.update((manifest.len() as u64).to_le_bytes());
    all.update(manifest);
    if let Some(lock) = lock {
        all.update([1]);
        all.update(lock);
    }
    all.finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::time::Duration;

    /// Installs with a fake runner whose `npm` exits with `code`; returns the npm verbs.
    fn install(root: &Path, code: i32) -> (Result<Option<PathBuf>, String>, Vec<String>) {
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        let (project, deps) = (root.join("project"), root.join("deps"));
        let result = install_deps(&project, &deps, &Host::from_env(), deadline, |command, _| {
            let copy = command.get_current_dir()?;
            assert!(copy.starts_with(&deps) && copy.join("package.json").is_file());
            let home = command.get_envs().find(|(name, _)| *name == "HOME");
            assert_eq!(home.and_then(|(_, value)| value), Some(copy.as_os_str()));
            let args: Vec<_> = command.get_args().skip(3).map(|arg| arg.to_string_lossy()).collect();
            let flags = "--ignore-scripts --no-audit --no-fund --allow-git=none --allow-directory=none";
            assert_eq!(args[2..].join(" "), flags);
            seen.push(args[1].to_string());
            // What a real npm would print goes to the log.
            let log = copy.with_extension("log");
            File::options().append(true).open(log).ok()?.write_all(b"boom").ok()?;
            Some(Output {
                status: ExitStatus::from_raw(code << 8),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        (result, seen)
    }

    #[test]
    fn installs_once_per_manifest_and_lock_and_reports_the_log() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-npmdeps-{}", std::process::id()));
        fs::create_dir_all(root.join("project"))?;
        fs::write(root.join("project/package.json"), r#"{"devDependencies":{"a":"1"}}"#)?;
        let (result, seen) = install(&root, 1);
        assert!(result.is_err_and(|reason| reason.contains("npm install failed") && reason.contains("boom")));
        assert_eq!(seen, ["install"]);
        let (first, seen) = install(&root, 0);
        assert_eq!(seen, ["install"]);
        assert!(
            first
                .as_ref()
                .is_ok_and(|path| path.as_ref().is_some_and(|path| path.ends_with("node_modules")))
        );
        assert_eq!(install(&root, 0), (first.clone(), Vec::new()));
        fs::write(root.join("project/package-lock.json"), "{}")?;
        let (second, seen) = install(&root, 0);
        assert_eq!(seen, ["ci"]);
        assert_ne!(second, first);
        fs::remove_dir_all(root)
    }
}
