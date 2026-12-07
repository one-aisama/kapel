//! Gate dependencies of a Python project without `uv` or `pyproject.toml`: a venv and an install of prebuilt packages (R-077, R-110).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use crate::host::Host;
use crate::prepare::isolated;
use crate::pyreqs;
use crate::pyuv::{self, claim, done, fresh, is_done, step, system_python, unmade};

/// As `pyuv::sync`, which takes a project that has a `pyproject.toml` when `uv` is on the host
/// path. Any other project gets a venv and the requirement list written from its declared lists,
/// installed by `uv` if it is there and by `pip` if not.
pub fn sync(
    folder: &Path,
    deps: &Path,
    host: &Host,
    deadline: Instant,
    mut run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<Option<PathBuf>, String> {
    let uv = std::env::split_paths(&host.path).any(|path| path.join("uv").is_file());
    if uv && folder.join("pyproject.toml").exists() {
        return pyuv::sync(folder, deps, host, deadline, run);
    }
    let Some((venv, _held)) = claim(folder, deps, deadline)? else {
        return Ok(None);
    };
    if is_done(&venv) {
        return Ok(Some(venv));
    }
    let list = pyreqs::list(folder)?;
    let log = fresh(&venv)?;
    let requirements = venv.with_extension("requirements");
    // Removed first and made anew, so that nothing is written through a link.
    let _ = fs::remove_file(&requirements);
    File::create_new(&requirements)
        .and_then(|mut file| file.write_all(list.as_bytes()))
        .map_err(|error| unmade(&venv, error))?;
    let command = |program: &str| {
        let mut command = isolated(program, host, deadline, Some(&log)).ok_or("no time left for the install")?;
        command.env("UV_CACHE_DIR", deps.join("uv-cache"));
        Ok::<_, String>(command)
    };
    let python = venv.join("bin/python");
    let (mut make, mut install) = if uv {
        let mut make = command("uv")?;
        make.args(["--no-config", "venv", "--no-python-downloads"]);
        if let Some(system) = system_python() {
            make.args(["--python", system]);
        }
        let mut install = command("uv")?;
        install
            .args(["--no-config", "pip", "install", "--only-binary", ":all:"])
            .args(["--link-mode", "copy", "--python"])
            .arg(&python);
        (make, install)
    } else {
        let mut make = command(system_python().unwrap_or("python3"))?;
        make.args(["-I", "-m", "venv"]);
        let mut install = command(python.to_str().ok_or("the venv path is not UTF-8")?)?;
        install
            .args(["-I", "-m", "pip", "--isolated", "install"])
            .args(["--only-binary=:all:", "--no-cache-dir"]);
        (make, install)
    };
    make.arg(&venv);
    install.arg("-r").arg(&requirements);
    step("making the venv", &mut make, deadline, &venv, &mut run)?;
    step("the install", &mut install, deadline, &venv, &mut run)?;
    done(&venv)?;
    Ok(Some(venv))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::time::Duration;

    #[test]
    fn pip_installs_without_uv_and_uv_without_a_pyproject() -> std::io::Result<()> {
        for uv in [false, true] {
            let root = std::env::temp_dir().join(format!("kapel-pylist-{}-{uv}", std::process::id()));
            fs::create_dir_all(root.join("unit"))?;
            fs::create_dir_all(root.join("bin"))?;
            fs::write(root.join("unit/requirements.txt"), "demo\n")?;
            if uv {
                fs::write(root.join("bin/uv"), "")?;
            }
            let mut host = Host::from_env();
            host.path = root.join("bin").into_os_string();
            let mut seen = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(120);
            let run = |command: &mut Command, _| {
                let args: Vec<_> = command.get_args().map(|arg| arg.to_string_lossy()).collect();
                seen.push(args.join(" "));
                Some(Output {
                    status: ExitStatus::from_raw(0),
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                })
            };
            let result = sync(&root.join("unit"), &root.join("deps"), &host, deadline, run);
            let venv = result.map_err(std::io::Error::other)?.unwrap_or_default();
            let list = venv.with_extension("requirements");
            assert_eq!(fs::read_to_string(&list)?, "demo \n");
            assert!(is_done(&venv) && seen.len() == 2);
            let (make, install) = if uv {
                ("uv --no-config venv", "uv --no-config pip install --only-binary :all:")
            } else {
                (
                    "-I -m venv",
                    "bin/python -I -m pip --isolated install --only-binary=:all:",
                )
            };
            assert!(seen[0].contains(make) && seen[0].ends_with(&format!(" {}", venv.display())));
            assert!(seen[1].contains(install), "{}", seen[1]);
            assert!(seen[1].ends_with(&format!("-r {}", list.display())));
            fs::remove_dir_all(root)?;
        }
        Ok(())
    }
}
