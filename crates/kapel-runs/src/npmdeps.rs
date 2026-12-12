//! Gate dependencies: the `node_modules` of a project, installed into its store (R-077, R-110).

use std::fs::{self, File};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use sha2::{Digest, Sha256};

use crate::boundedread;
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
    // The manifest's length keeps its end apart from the lock; stable across Rust versions.
    let mut hash = Sha256::new();
    hash.update((manifest.len() as u64).to_le_bytes());
    hash.update(&manifest);
    if let Some(lock) = &lock {
        hash.update([1]);
        hash.update(lock);
    }
    let name = format!("node-{}", &format!("{:x}", hash.finalize())[..16]);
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
        give_lock(&copy, folder, lock.is_none());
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
    give_lock(&copy, folder, lock.is_none());
    Ok(Some(modules))
}

/// Copies the lock npm wrote in `copy` into `folder` when it had none. The file is made new,
/// so nothing is written over, nor through a link; a failure only leaves the folder as it was.
fn give_lock(copy: &Path, folder: &Path, missing: bool) {
    if !missing {
        return;
    }
    if let Ok(Some(lock)) = read(&copy.join("package-lock.json"))
        && let Ok(mut file) = File::create_new(folder.join("package-lock.json"))
    {
        let _ = file.write_all(&lock);
    }
}

/// The bytes of the regular file at `path`; `None` if nothing is there, a link is refused.
fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => boundedread::read(path).map(Some).map_err(|error| error.to_string()),
        _ => Err(format!("{} is a link or not a readable file", path.display())),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Installs with a fake runner whose `npm` ends as the program `npm` does; returns the npm verbs.
    fn install(root: &Path, npm: &str) -> (Result<Option<PathBuf>, String>, Vec<String>) {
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
            fs::write(copy.with_extension("log"), "boom").ok()?;
            Command::new(npm).output().ok()
        });
        (result, seen)
    }

    #[test]
    fn installs_once_per_manifest_and_lock_and_reports_the_log() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-npmdeps-{}", std::process::id()));
        fs::create_dir_all(root.join("project"))?;
        fs::write(root.join("project/package.json"), r#"{"devDependencies":{"a":"1"}}"#)?;
        let (result, seen) = install(&root, "false");
        assert!(result.is_err_and(|reason| reason.contains("npm install failed") && reason.contains("boom")));
        assert_eq!(seen, ["install"]);
        let (first, seen) = install(&root, "true");
        assert_eq!(seen, ["install"]);
        assert!(matches!(&first, Ok(Some(path)) if path.ends_with("node_modules")));
        assert_eq!(install(&root, "true"), (first.clone(), Vec::new()));
        fs::write(root.join("project/package-lock.json"), "{}")?;
        let (second, seen) = install(&root, "true");
        assert_eq!(seen, ["ci"]);
        assert_ne!(second, first);
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_folder_without_a_lock_gets_the_one_npm_wrote_even_from_the_cache() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-npmdeps-lock-{}", std::process::id()));
        let deadline = Instant::now() + Duration::from_secs(60);
        let deps = root.join("deps");
        let mut runs = 0;
        for name in ["one", "two"] {
            let folder = root.join(name);
            fs::create_dir_all(&folder)?;
            fs::write(folder.join("package.json"), r#"{"dependencies":{"a":"1"}}"#)?;
            let result = install_deps(&folder, &deps, &Host::from_env(), deadline, |command, _| {
                runs += 1;
                fs::write(command.get_current_dir()?.join("package-lock.json"), "{\"npm\":1}").ok()?;
                Command::new("true").output().ok()
            });
            assert!(result.is_ok_and(|path| path.is_some()), "{name}");
            assert_eq!(
                fs::read_to_string(folder.join("package-lock.json"))?,
                "{\"npm\":1}",
                "{name}"
            );
        }
        // The first run installed; the second found the copy of the same fingerprint.
        assert_eq!(runs, 1);
        fs::remove_dir_all(root)
    }

    #[test]
    fn refuses_links_remakes_a_half_made_folder_and_skips_without_dependencies() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-npmdeps-refusals-{}", std::process::id()));
        fs::create_dir_all(root.join("project"))?;
        assert_eq!(install(&root, "true"), (Ok(None), Vec::new()));
        let manifest = root.join("project/package.json");
        fs::write(&manifest, r#"{"name":"a","dependencies":{}}"#)?;
        assert_eq!(install(&root, "true"), (Ok(None), Vec::new()));
        fs::write(&manifest, r#"{"dependencies":{"a":"1"}}"#)?;
        fs::write(root.join("project/package-lock.json"), "{}")?;
        let (first, _) = install(&root, "true");
        let Some(copy) = first.as_ref().ok().and_then(Option::as_deref).and_then(Path::parent) else {
            return Err(std::io::Error::other("no install"));
        };
        let copy = copy.to_path_buf();

        // Without the mark of completion the folder is emptied and filled again.
        fs::remove_file(copy.join("done"))?;
        fs::write(copy.join("stale"), "")?;
        assert_eq!(install(&root, "true"), (first.clone(), vec!["ci".to_string()]));
        assert!(!copy.join("stale").exists());

        let guard = copy.with_extension("lock");
        let lock = root.join("project/package-lock.json");
        for path in [manifest, lock, root.join("deps"), copy, guard] {
            let aside = root.join("aside");
            fs::rename(&path, &aside)?;
            std::os::unix::fs::symlink(&aside, &path)?;
            let (result, seen) = install(&root, "true");
            assert!(
                result.is_err_and(|reason| reason.contains("link")),
                "{}",
                path.display()
            );
            assert!(seen.is_empty());
            fs::remove_file(&path)?;
            fs::rename(&aside, &path)?;
        }
        assert_eq!(install(&root, "true"), (first, Vec::new()));
        fs::remove_dir_all(root)
    }
}
