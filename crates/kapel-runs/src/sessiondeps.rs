//! Prepared dependencies of a session folder: installed into the project store as the gate does (R-077, R-057).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use crate::host::Host;
use crate::npmdeps::install_deps;
use crate::prepare::finish;
use crate::pylist;
use crate::store::ProjectStore;

/// The lock files an install may write into the folder.
const LOCKS: [&str; 2] = ["uv.lock", "package-lock.json"];

/// The time limit of both installs together.
const TIMEOUT: Duration = Duration::from_secs(600);

/// Installs what `folder` declares into the store of `project` and returns the variables a
/// session of that folder gets; none when nothing is declared, and none outside Linux. The
/// venv stays in the store; `node_modules` is copied, so a session cannot change the gate's.
pub fn prepare(folder: &Path, project: &str, host: &Host) -> Result<Vec<(String, OsString)>, String> {
    prepare_with(folder, project, host, finish)
}

fn prepare_with(
    folder: &Path,
    project: &str,
    host: &Host,
    mut run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<Vec<(String, OsString)>, String> {
    if !cfg!(target_os = "linux") {
        return Ok(Vec::new());
    }
    let failed = |error: std::io::Error| format!("the session dependencies could not be prepared: {error}");
    let store = ProjectStore::new(&host.data_home, OsStr::new(project)).ok_or("no project store")?;
    let _in_use = store.lock_in_use().map_err(failed)?;
    store.create().map_err(failed)?;
    let root = fs::canonicalize(store.root()).map_err(failed)?;
    if root.starts_with(fs::canonicalize(folder).map_err(failed)?) {
        return Err("the project store lies inside the session folder".to_owned());
    }
    let deps = store.root().join("deps");
    let deadline = Instant::now() + TIMEOUT;
    let had: Vec<_> = LOCKS.iter().map(|name| folder.join(name).exists()).collect();
    let installed = pylist::sync(folder, &deps, host, deadline, &mut run)
        .and_then(|venv| Ok((venv, install_deps(folder, &deps, host, deadline, &mut run)?)));
    // The installs write a resolved lock into a folder that has none: not a file of the session.
    for (name, had) in LOCKS.iter().zip(had) {
        if !had {
            let _ = fs::remove_file(folder.join(name));
        }
    }
    let (venv, modules) = installed?;
    let (mut vars, mut front) = (Vec::new(), Vec::new());
    if let Some(venv) = venv {
        front.push(venv.join("bin"));
        for name in ["VIRTUAL_ENV", "UV_PROJECT_ENVIRONMENT"] {
            vars.push((name.to_owned(), venv.clone().into_os_string()));
        }
        vars.push(("UV_NO_SYNC".to_owned(), "1".into()));
    }
    if let Some(modules) = modules {
        let place = folder.join("node_modules");
        exclude(folder).map_err(failed)?;
        match fs::symlink_metadata(&place) {
            Err(error) if error.kind() == ErrorKind::NotFound => copy(&modules, &place)?,
            Err(error) => return Err(failed(error)),
            Ok(_) => {}
        }
        front.push(place.join(".bin"));
    }
    if !front.is_empty() {
        front.extend(std::env::split_paths(&host.path));
        let path = std::env::join_paths(front).map_err(|error| error.to_string())?;
        vars.push(("PATH".to_owned(), path));
    }
    Ok(vars)
}

/// Keeps the copy out of the commits of the session.
fn exclude(folder: &Path) -> std::io::Result<()> {
    let info = folder.join(".git/info");
    let file = info.join("exclude");
    // A session can write here: a link would lead this write elsewhere.
    if [folder.join(".git"), info.clone(), file.clone()]
        .iter()
        .any(|path| path.is_symlink())
    {
        return Err(std::io::Error::other("a link at .git/info/exclude"));
    }
    fs::create_dir_all(info)?;
    let mut text = match fs::read_to_string(&file) {
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        read => read?,
    };
    if text.lines().any(|line| line == "node_modules") {
        return Ok(());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str("node_modules\n");
    fs::write(file, text)
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let status = Command::new("cp").arg("-a").arg("--").arg(from).arg(to).status();
    if status.is_ok_and(|status| status.success()) {
        return Ok(());
    }
    // A half copy would be taken for a whole one the next time.
    let _ = fs::remove_dir_all(to);
    Err(format!("cannot copy {} to {}", from.display(), to.display()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn declared_dependencies_give_the_environment_and_a_copy() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-sessiondeps-{}", std::process::id()));
        let unit = root.join("unit");
        fs::create_dir_all(&unit)?;
        let mut host = Host::from_env();
        host.data_home = root.join("data");
        let store = ProjectStore::new(&host.data_home, OsStr::new("demo")).ok_or(ErrorKind::InvalidInput)?;
        assert_eq!(prepare_with(&unit, "demo", &host, |_, _| None), Ok(Vec::new()));
        fs::write(unit.join("requirements.txt"), "demo\n")?;
        fs::write(unit.join("package.json"), r#"{"dependencies":{"a":"1"}}"#)?;
        // A fake installer: succeeds, and leaves a package where npm would.
        let install = |command: &mut Command, _| {
            assert!(store.try_lock_for_removal().ok()?.is_none());
            if let Some(copy) = command.get_current_dir().filter(|at| at.starts_with(store.root())) {
                fs::create_dir_all(copy.join("node_modules")).ok()?;
                fs::write(copy.join("node_modules/a"), "gate").ok()?;
            }
            Command::new("true").output().ok()
        };
        let vars = prepare_with(&unit, "demo", &host, install).map_err(std::io::Error::other)?;
        let var = |name: &str| vars.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone());
        let venv = std::path::PathBuf::from(var("VIRTUAL_ENV").unwrap_or_default());
        assert!(venv.starts_with(store.root().join("deps")));
        assert_eq!(var("UV_PROJECT_ENVIRONMENT"), var("VIRTUAL_ENV"));
        assert_eq!(var("UV_NO_SYNC"), Some("1".into()));
        let path = var("PATH").unwrap_or_default();
        let front: Vec<_> = std::env::split_paths(&path).take(2).collect();
        assert_eq!(front, [venv.join("bin"), unit.join("node_modules/.bin")]);
        assert!(!unit.join("node_modules").is_symlink());
        fs::write(unit.join("node_modules/a"), "session")?;
        // What is there already is kept, and the exclude line is written once.
        assert_eq!(prepare_with(&unit, "demo", &host, |_, _| None), Ok(vars.clone()));
        assert_eq!(fs::read_to_string(unit.join("node_modules/a"))?, "session");
        assert_eq!(fs::read_to_string(unit.join(".git/info/exclude"))?, "node_modules\n");
        fs::remove_dir_all(unit.join("node_modules"))?;
        assert!(prepare_with(&unit, "demo", &host, |_, _| None).is_ok());
        assert_eq!(fs::read_to_string(unit.join("node_modules/a"))?, "gate");
        fs::remove_dir_all(root)
    }

    #[test]
    fn an_install_leaves_no_new_lock_file() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-sessionlocks-{}", std::process::id()));
        let unit = root.join("unit");
        fs::create_dir_all(&unit)?;
        let mut host = Host::from_env();
        host.data_home = root.join("data");
        fs::write(unit.join("requirements.txt"), "demo\n")?;
        fs::write(unit.join("package.json"), r#"{"dependencies":{"a":"1"}}"#)?;
        fs::write(unit.join("uv.lock"), "mine")?;
        let root = root.join("data");
        let install = |command: &mut Command, _| {
            if let Some(copy) = command.get_current_dir().filter(|at| at.starts_with(&root)) {
                fs::create_dir_all(copy.join("node_modules")).ok()?;
            }
            fs::write(unit.join("uv.lock"), "resolved").ok()?;
            fs::write(unit.join("package-lock.json"), "resolved").ok()?;
            Command::new("true").output().ok()
        };
        prepare_with(&unit, "demo", &host, install).map_err(std::io::Error::other)?;
        assert!(!unit.join("package-lock.json").exists());
        assert!(unit.join("uv.lock").exists());
        fs::remove_dir_all(root)
    }
}
