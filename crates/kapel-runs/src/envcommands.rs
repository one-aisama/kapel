//! Commands of the gate's Python tools in an environment that holds their module without the console script.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::envrunners::{LIBRARY, RUNNERS};

/// Whether a python of `venv` holds `tool` as a module that `-m` can run.
pub fn has_module(venv: &Path, tool: &str) -> bool {
    let runs =
        |site: PathBuf| site.join(tool).join("__main__.py").is_file() || site.join(format!("{tool}.py")).is_file();
    site_packages(venv).any(runs)
}

/// Whether a python of `venv` can import the package `name`.
pub(crate) fn has_package(venv: &Path, name: &str) -> bool {
    site_packages(venv).any(|site| site.join(name).join("__init__.py").is_file())
}

fn site_packages(venv: &Path) -> impl Iterator<Item = PathBuf> {
    let versions = fs::read_dir(venv.join("lib")).into_iter().flatten().flatten();
    let pythons = versions.filter(|entry| entry.file_name().to_string_lossy().starts_with("python"));
    pythons.map(|entry| entry.path().join("site-packages"))
}

/// Gives `venv/bin` a command for each runner it holds as a module only; a link there is replaced, not followed.
pub fn give_commands(venv: &Path) -> Result<(), String> {
    let bin = venv.join("bin");
    let real = fs::symlink_metadata(&bin).is_ok_and(|found| found.is_dir());
    if !real || !bin.join("python").exists() {
        return Ok(());
    }
    let lacking = RUNNERS
        .iter()
        .filter(|tool| **tool != LIBRARY && !bin.join(tool).is_file() && has_module(venv, tool));
    for tool in lacking {
        write_command(&bin, tool).map_err(|error| format!("the command {tool} could not be written: {error}"))?;
    }
    Ok(())
}

fn write_command(bin: &Path, tool: &str) -> std::io::Result<()> {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let half = bin.join(format!(".{tool}.{}.{call}", std::process::id()));
    let script = format!("#!/bin/sh\nexec \"$(dirname -- \"$0\")/python\" -m {tool} \"$@\"\n");
    let written = fs::File::options()
        .write(true)
        .create_new(true)
        .open(&half)
        .and_then(|mut file| {
            file.write_all(script.as_bytes())?;
            #[cfg(unix)]
            file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
            Ok(())
        })
        .and_then(|()| fs::rename(&half, bin.join(tool)));
    if written.is_err() {
        drop(fs::remove_file(&half));
    }
    written
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    struct Venv(PathBuf);

    impl Venv {
        fn new(test: &str) -> std::io::Result<Self> {
            let name = format!("kapel-envcommands-{}-{test}", std::process::id());
            let venv = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(venv.0.join("bin"))?;
            fs::create_dir_all(venv.0.join("lib/python3.12/site-packages"))?;
            fs::write(venv.0.join("bin/python"), "")?;
            Ok(venv)
        }

        fn module(&self, name: &str) -> std::io::Result<()> {
            let module = self.0.join("lib/python3.12/site-packages").join(name);
            fs::create_dir_all(&module)?;
            fs::write(module.join("__main__.py"), "")
        }
    }

    impl Drop for Venv {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn each_tool_held_as_a_module_gets_a_command_that_runs_the_python_beside_it() -> std::io::Result<()> {
        let venv = Venv::new("given")?;
        for tool in ["pytest", "coverage"] {
            venv.module(tool)?;
        }
        assert_eq!(give_commands(&venv.0), Ok(()));
        for tool in ["pytest", "coverage"] {
            let command = venv.0.join("bin").join(tool);
            let text = format!("#!/bin/sh\nexec \"$(dirname -- \"$0\")/python\" -m {tool} \"$@\"\n");
            assert_eq!(fs::read_to_string(&command)?, text);
            assert_eq!(fs::metadata(&command)?.permissions().mode() & 0o777, 0o755);
        }
        assert!(!venv.0.join("bin/mypy").exists());
        assert_eq!(fs::read_dir(venv.0.join("bin"))?.count(), 3);
        Ok(())
    }

    #[test]
    fn a_command_that_is_there_stays_and_a_link_is_not_written_through() -> std::io::Result<()> {
        let venv = Venv::new("link")?;
        for tool in ["ruff", "mypy"] {
            venv.module(tool)?;
        }
        fs::write(venv.0.join("bin/ruff"), "own")?;
        let outside = venv.0.join("outside");
        symlink(&outside, venv.0.join("bin/mypy"))?;
        assert_eq!(give_commands(&venv.0), Ok(()));
        assert_eq!(fs::read_to_string(venv.0.join("bin/ruff"))?, "own");
        assert!(!outside.exists());
        assert!(!venv.0.join("bin/mypy").is_symlink() && venv.0.join("bin/mypy").is_file());
        Ok(())
    }

    #[test]
    fn a_folder_without_a_main_or_without_a_python_gives_no_command() -> std::io::Result<()> {
        let venv = Venv::new("none")?;
        fs::create_dir_all(venv.0.join("lib/python3.12/site-packages/nose2"))?;
        assert!(!has_module(&venv.0, "nose2"));
        venv.module("pytest")?;
        fs::remove_file(venv.0.join("bin/python"))?;
        assert_eq!(give_commands(&venv.0), Ok(()));
        assert!(!venv.0.join("bin/pytest").exists());
        Ok(())
    }
}
