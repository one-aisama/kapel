//! Gate tools: a pinned bandit and a pinned eslint installed into the project store (R-158).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use crate::host::Host;
use crate::prepare::isolated;

/// The release 1.9.4 of `bandit` on the Python package index.
const BANDIT: &str = "1.9.4";

/// Bandit and its dependencies, each pinned by the hashes of its files.
const REQUIREMENTS: &str = include_str!("../../../templates/default-system/tools/bandit-requirements.txt");

/// Written last: a copy without it is half made or was installed without hashes.
const DONE: &str = "done-hashed";

/// The release of `eslint` that its `package.json` pins.
const ESLINT: &str = "10.15.0";

/// The pinned eslint, its locked dependencies with their hashes, and the security rules.
const ESLINT_FILES: [(&str, &str); 3] = [
    (
        "package.json",
        include_str!("../../../templates/default-system/tools/eslint/package.json"),
    ),
    (
        "package-lock.json",
        include_str!("../../../templates/default-system/tools/eslint/package-lock.json"),
    ),
    (
        "eslint.config.mjs",
        include_str!("../../../templates/default-system/tools/eslint/eslint.config.mjs"),
    ),
];

/// The folder of the pinned eslint and its rules under `store_tools_dir`, installed if no
/// complete copy is there. `run` and the error are as for [`install_bandit`].
pub fn install_eslint(
    store_tools_dir: &Path,
    host: &Host,
    deadline: Instant,
    mut run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<PathBuf, String> {
    if !store_tools_dir.is_absolute() {
        return Err("the tools folder is not an absolute path".to_owned());
    }
    let copy = store_tools_dir.join(format!("eslint-{ESLINT}"));
    if copy.is_symlink() {
        return Err(format!("{} is a link", copy.display()));
    }
    // `npm ci` writes no such file: it is ours alone.
    let done = copy.join("done");
    if done.is_file() {
        return Ok(copy);
    }
    if copy.exists() {
        fs::remove_dir_all(&copy).map_err(|error| format!("cannot remove a half made copy: {error}"))?;
    }
    fs::create_dir_all(&copy).map_err(|error| format!("cannot make the tools folder: {error}"))?;
    for (name, text) in ESLINT_FILES {
        fs::write(copy.join(name), text).map_err(|error| format!("cannot write {name}: {error}"))?;
    }

    let npm = if cfg!(windows) { "npm.cmd" } else { "npm" };
    let mut command = isolated(npm, host, deadline, None).ok_or("no time left for the install")?;
    // A home of its own: the settings and the cache of the user are not read.
    command
        .args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"])
        .current_dir(&copy)
        .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &copy);
    let output = run(&mut command, deadline).ok_or("npm gave no result")?;
    if !output.status.success() {
        return Err(format!("npm ci failed: {}", output.status));
    }

    fs::write(done, "").map_err(|error| format!("cannot mark the copy done: {error}"))?;
    Ok(copy)
}

/// The bin folder of the pinned bandit under `store_tools_dir`, installed if no complete copy
/// is there. `run` runs one command until the deadline, as `prepare::finish` does. The error
/// is the reason.
pub fn install_bandit(
    store_tools_dir: &Path,
    host: &Host,
    deadline: Instant,
    run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<PathBuf, String> {
    // The sandbox always shows `/usr`: a venv of its python runs there.
    let system = ["/usr/bin/python3", "/usr/local/bin/python3"]
        .map(Path::new)
        .into_iter()
        .find(|path| fs::canonicalize(path).is_ok_and(|real| real.starts_with("/usr")));
    install_from(system, store_tools_dir, host, deadline, run)
}

/// [`install_bandit`] with the system python of the device, if it has one.
fn install_from(
    system: Option<&Path>,
    store_tools_dir: &Path,
    host: &Host,
    deadline: Instant,
    mut run: impl FnMut(&mut Command, Instant) -> Option<Output>,
) -> Result<PathBuf, String> {
    // The commands run in `/`: a relative folder would lie elsewhere for them.
    if !store_tools_dir.is_absolute() {
        return Err("the tools folder is not an absolute path".to_owned());
    }
    let venv = store_tools_dir.join(format!("bandit-{BANDIT}"));
    if venv.is_symlink() {
        return Err(format!("{} is a link", venv.display()));
    }
    let bin = venv.join(if cfg!(windows) { "Scripts" } else { "bin" });
    let python = bin.join(if cfg!(windows) { "python.exe" } else { "python" });
    // Without a system python the sandbox shows the interpreter the link leads to.
    let reachable = fs::canonicalize(&python).is_ok_and(|real| system.is_none() || real.starts_with("/usr"));
    if venv.join(DONE).is_file() && reachable {
        return Ok(bin);
    }
    if venv.exists() {
        fs::remove_dir_all(&venv).map_err(|error| format!("cannot remove a half made copy: {error}"))?;
    }
    fs::create_dir_all(store_tools_dir).map_err(|error| format!("cannot make the tools folder: {error}"))?;

    // Removed first, so that a link in its place is not written through.
    let requirements = store_tools_dir.join("bandit-requirements.txt");
    let _ = fs::remove_file(&requirements);
    fs::write(&requirements, REQUIREMENTS).map_err(|error| format!("cannot write the requirements: {error}"))?;

    let mut step = |program: &Path, args: &[&str], path: Option<&Path>| {
        let name = program.display();
        let program = program.to_str().ok_or_else(|| format!("{name} is not UTF-8"))?;
        let mut command = isolated(program, host, deadline, None).ok_or("no time left for the install")?;
        command.args(args).args(path);
        let output = run(&mut command, deadline).ok_or_else(|| format!("{name} gave no result"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!("{name} {} failed: {}", args.join(" "), output.status))
        }
    };
    let uv = Path::new("uv");
    if step(uv, &["--version"], None).is_ok() {
        let python = python.to_str().ok_or("the tools folder is not UTF-8")?;
        let mut make = vec!["--no-config", "venv"];
        if let Some(system) = system.and_then(Path::to_str) {
            make.extend(["--python", system]);
        }
        step(uv, &make, Some(&venv))?;
        let install = [
            "--no-config",
            "pip",
            "install",
            "--python",
            python,
            "--require-hashes",
            "-r",
        ];
        step(uv, &install, Some(&requirements))?;
    } else {
        let base = system.unwrap_or(Path::new("python3"));
        step(base, &["-I", "-m", "venv"], Some(&venv))?;
        let install = ["-I", "-m", "pip", "--isolated", "install", "--require-hashes", "-r"];
        step(&python, &install, Some(&requirements))?;
    }

    fs::write(venv.join(DONE), "").map_err(|error| format!("cannot mark the copy done: {error}"))?;
    Ok(bin)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::time::Duration;

    /// Installs into `tools` with a fake runner: a command line holding `failing` exits 1.
    /// Returns the result and the command lines.
    fn install(tools: &Path, failing: &str) -> (Result<PathBuf, String>, Vec<String>) {
        install_on(None, tools, failing)
    }

    fn install_on(system: Option<&Path>, tools: &Path, failing: &str) -> (Result<PathBuf, String>, Vec<String>) {
        let mut seen = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = install_from(system, tools, &Host::from_env(), deadline, |command, _| {
            assert_eq!(command.get_current_dir(), Some(Path::new("/")));
            let args: Vec<_> = command.get_args().map(|arg| arg.to_string_lossy()).collect();
            // The first two arguments are those of `timeout`.
            let line = args[3..].join(" ");
            let code = i32::from(line.contains(failing));
            if code == 0 && line.contains("venv ") {
                let bin = tools.join("bandit-1.9.4/bin");
                fs::create_dir_all(&bin).ok()?;
                symlink("/usr/bin/env", bin.join("python")).ok()?;
            }
            seen.push(line);
            Some(Output {
                status: ExitStatus::from_raw(code << 8),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        (result, seen)
    }

    fn temp(test: &str) -> PathBuf {
        let name = format!("kapel-toolinstall-{}-{test}", std::process::id());
        std::env::temp_dir().join(name)
    }

    #[test]
    fn uv_installs_once_and_a_half_made_copy_is_made_again() -> std::io::Result<()> {
        let root = temp("uv");
        let venv = root.join("bandit-1.9.4");
        fs::create_dir_all(&venv)?;
        // The mark of a copy installed without hashes.
        fs::write(venv.join("done"), "")?;
        fs::write(venv.join("left-over"), "")?;
        let (result, seen) = install(&root, "never");
        assert_eq!(result, Ok(venv.join("bin")));
        assert!(!venv.join("left-over").exists());
        let python = venv.join("bin/python");
        let requirements = root.join("bandit-requirements.txt");
        assert_eq!(fs::read_to_string(&requirements)?, REQUIREMENTS);
        let expected = [
            "uv --version".to_owned(),
            format!("uv --no-config venv {}", venv.display()),
            format!(
                "uv --no-config pip install --python {} --require-hashes -r {}",
                python.display(),
                requirements.display()
            ),
        ];
        assert_eq!(seen, expected);
        assert_eq!(install(&root, "never"), (Ok(venv.join("bin")), Vec::new()));
        fs::remove_dir_all(root)
    }

    #[test]
    fn without_uv_pip_installs_and_a_failure_leaves_no_done_mark() -> std::io::Result<()> {
        let root = temp("pip");
        let venv = root.join("bandit-1.9.4");
        let (result, seen) = install(&root, "pip install");
        assert!(result.is_err_and(|reason| reason.contains("failed")));
        assert!(!venv.join(DONE).exists());
        assert_eq!(seen.len(), 3);
        let (result, seen) = install(&root, "uv ");
        assert_eq!(result, Ok(venv.join("bin")));
        let python = venv.join("bin/python");
        let expected = [
            "uv --version".to_owned(),
            format!("python3 -I -m venv {}", venv.display()),
            format!(
                "{} -I -m pip --isolated install --require-hashes -r {}",
                python.display(),
                root.join("bandit-requirements.txt").display()
            ),
        ];
        assert_eq!(seen, expected);
        fs::remove_dir_all(root)
    }

    #[test]
    fn the_system_python_makes_the_venv_and_replaces_an_unreachable_copy() -> std::io::Result<()> {
        let root = temp("system");
        let venv = root.join("bandit-1.9.4");
        fs::create_dir_all(venv.join("bin"))?;
        fs::write(root.join("managed"), "")?;
        symlink(root.join("managed"), venv.join("bin/python"))?;
        fs::write(venv.join(DONE), "")?;
        // Without a system python the sandbox shows the managed one: the copy stays.
        assert_eq!(install(&root, "never"), (Ok(venv.join("bin")), Vec::new()));
        let system = Some(Path::new("/usr/bin/python3"));
        let (result, seen) = install_on(system, &root, "never");
        assert_eq!(result, Ok(venv.join("bin")));
        let made = format!("uv --no-config venv --python /usr/bin/python3 {}", venv.display());
        assert_eq!(seen[1], made);
        assert!(install_on(system, &root, "never").1.is_empty());
        fs::remove_dir_all(&venv)?;
        let (_, seen) = install_on(system, &root, "uv ");
        let made = format!("/usr/bin/python3 -I -m venv {}", venv.display());
        assert_eq!(seen[1], made);
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_linked_target_is_refused() -> std::io::Result<()> {
        let root = temp("linked");
        fs::create_dir_all(root.join("elsewhere"))?;
        symlink(root.join("elsewhere"), root.join("bandit-1.9.4"))?;
        let (result, seen) = install(&root, "never");
        assert!(result.is_err_and(|reason| reason.contains("is a link")));
        assert!(seen.is_empty());
        fs::remove_dir_all(root)
    }

    /// Installs eslint with a fake runner whose `npm` exits with `code`.
    fn eslint(tools: &Path, code: i32) -> (Result<PathBuf, String>, usize) {
        let mut runs = 0;
        let deadline = Instant::now() + Duration::from_secs(60);
        let result = install_eslint(tools, &Host::from_env(), deadline, |command, _| {
            runs += 1;
            let copy = tools.join("eslint-10.15.0");
            assert_eq!(command.get_current_dir(), Some(copy.as_path()));
            let home = command.get_envs().find(|(name, _)| *name == "HOME");
            assert_eq!(home.and_then(|(_, value)| value), Some(copy.as_os_str()));
            let args: Vec<_> = command.get_args().skip(3).collect();
            assert_eq!(args, ["npm", "ci", "--ignore-scripts", "--no-audit", "--no-fund"]);
            Some(Output {
                status: ExitStatus::from_raw(code << 8),
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        });
        (result, runs)
    }

    #[test]
    fn eslint_is_marked_done_last_and_a_half_made_copy_is_made_again() -> std::io::Result<()> {
        let root = temp("eslint");
        let copy = root.join("eslint-10.15.0");
        let (result, runs) = eslint(&root, 1);
        assert!(result.is_err_and(|reason| reason.contains("npm ci failed")));
        assert_eq!(runs, 1);
        assert!(!copy.join("done").exists());
        fs::write(copy.join("left-over"), "")?;
        assert_eq!(eslint(&root, 0), (Ok(copy.clone()), 1));
        assert!(!copy.join("left-over").exists());
        for (name, text) in ESLINT_FILES {
            assert_eq!(fs::read_to_string(copy.join(name))?, text);
        }
        let pinned = format!("\"eslint\": \"{ESLINT}\"");
        assert!(ESLINT_FILES[0].1.contains(&pinned));
        assert_eq!(eslint(&root, 0), (Ok(copy), 0));
        fs::remove_dir_all(root)
    }

    #[test]
    fn a_linked_eslint_target_is_refused() -> std::io::Result<()> {
        let root = temp("eslint-linked");
        fs::create_dir_all(root.join("elsewhere"))?;
        symlink(root.join("elsewhere"), root.join("eslint-10.15.0"))?;
        let (result, runs) = eslint(&root, 0);
        assert!(result.is_err_and(|reason| reason.contains("is a link")));
        assert_eq!(runs, 0);
        fs::remove_dir_all(root)
    }
}
