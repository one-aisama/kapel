//! Gate dependencies of a Python project without `uv` or `pyproject.toml`: a venv and an install of prebuilt packages (R-077, R-110).

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use crate::envrunners;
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
    let mut list = pyreqs::list(folder)?;
    list.extend(envrunners::wanted(deps).iter().map(|name| format!("{name}\n")));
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
    // Each command is built just before it runs: its `timeout` takes the time left then.
    let mut make = if uv {
        let mut make = command("uv")?;
        make.args(["--no-config", "venv", "--no-python-downloads"]);
        if let Some(system) = system_python() {
            make.args(["--python", system]);
        }
        make
    } else {
        let mut make = command(system_python().unwrap_or("python3"))?;
        make.args(["-I", "-m", "venv"]);
        make
    };
    make.arg(&venv);
    step("making the venv", &mut make, deadline, &venv, &mut run)?;
    let mut install = if uv {
        let mut install = command("uv")?;
        install
            .args(["--no-config", "pip", "install", "--only-binary", ":all:"])
            .args(["--link-mode", "copy", "--python"])
            .arg(&python);
        install
    } else {
        let mut install = command(python.to_str().ok_or("the venv path is not UTF-8")?)?;
        install.args(["-I", "-m", "pip", "--isolated", "install"]).args([
            "--only-binary=:all:",
            "--no-cache-dir",
            "--disable-pip-version-check",
        ]);
        install
    };
    install.arg("-r").arg(&requirements);
    step("the install", &mut install, deadline, &venv, &mut run)?;
    done(&venv)?;
    Ok(Some(venv))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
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
                std::thread::sleep(Duration::from_millis(1100));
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
            // The third argument of `timeout`: the install gets only the time still left.
            let secs = |run: usize| seen[run].split(' ').nth(2).and_then(|secs| secs.parse::<u64>().ok());
            assert!(secs(1) < secs(0));
            assert!(seen[1].ends_with(&format!("-r {}", list.display())));
            fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[test]
    fn a_wanted_runner_is_installed_into_a_venv_of_another_name() -> std::io::Result<()> {
        let root = std::env::temp_dir().join(format!("kapel-pylist-runner-{}", std::process::id()));
        fs::create_dir_all(root.join("unit"))?;
        fs::write(root.join("unit/requirements.txt"), "demo\n")?;
        let mut host = Host::from_env();
        host.path = root.join("bin").into_os_string();
        let (unit, deps) = (root.join("unit"), root.join("deps"));
        let ok = |_: &mut Command, _| {
            Some(Output {
                status: ExitStatus::from_raw(0),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        let plain = sync(&unit, &deps, &host, deadline, ok).map_err(std::io::Error::other)?;
        envrunners::want(&deps, "pytest").map_err(std::io::Error::other)?;
        let wanted = sync(&unit, &deps, &host, deadline, ok).map_err(std::io::Error::other)?;
        let (plain, wanted) = (plain.unwrap_or_default(), wanted.unwrap_or_default());
        assert_ne!(plain, wanted);
        assert_eq!(
            fs::read_to_string(wanted.with_extension("requirements"))?,
            "demo \npytest\n"
        );
        fs::remove_dir_all(root)
    }

    #[test]
    fn the_real_pip_and_uv_install_a_local_wheel() -> std::io::Result<()> {
        let mut host = Host::from_env();
        let mut folders: Vec<_> = std::env::split_paths(&host.path).collect();
        folders.push(host.home.join(".local/bin"));
        let find = |name: &str| folders.iter().map(|at| at.join(name)).find(|path| path.is_file());
        let (Some(timeout), Some(python)) = (find("timeout"), find("python3")) else {
            eprintln!("skipped: no timeout or no python3");
            return Ok(());
        };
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
        for uv in [false, true] {
            let found = if uv { find("uv") } else { None };
            if uv && found.is_none() {
                eprintln!("skipped the uv route: no uv on the path or in ~/.local/bin");
                continue;
            }
            let system = system_python().map_or(python.clone(), PathBuf::from);
            let modules = ["-I", "-c", "import venv, ensurepip"];
            if !uv && !Command::new(system).args(modules).status()?.success() {
                eprintln!("skipped the pip route: python3 without venv or pip");
                continue;
            }
            let root = std::env::temp_dir().join(format!("kapel-pylist-real-{}-{uv}", std::process::id()));
            // A path of only these programs: the pip route must not see an installed uv.
            let bin = root.join("bin");
            fs::create_dir_all(&bin)?;
            fs::create_dir_all(root.join("unit/wheels"))?;
            symlink(&timeout, bin.join("timeout"))?;
            symlink(&python, bin.join("python3"))?;
            if let Some(found) = found {
                symlink(found, bin.join("uv"))?;
            }
            host.path = bin.into_os_string();
            let name = "wheels/demo-1.0-py3-none-any.whl";
            fs::write(root.join("unit/requirements.txt"), format!("{name}\n"))?;
            let made = Command::new(&python)
                .args(["-I", "-c", wheel])
                .arg(root.join("unit").join(name))
                .status()?;
            assert!(made.success());
            let deadline = Instant::now() + Duration::from_secs(120);
            let run = |command: &mut Command, _| command.output().ok();
            let result = sync(&root.join("unit"), &root.join("deps"), &host, deadline, run);
            let venv = result.map_err(std::io::Error::other)?.unwrap_or_default();
            let installed = fs::read_dir(venv.join("lib"))?
                .flatten()
                .any(|lib| lib.path().join("site-packages/demo/__init__.py").is_file());
            assert!(installed && is_done(&venv), "uv: {uv}");
            fs::remove_dir_all(root)?;
        }
        Ok(())
    }
}
