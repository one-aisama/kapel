//! Test runners a project's gate environment must hold: the wanted list and the missing check.

use std::fs;
use std::path::Path;

use crate::envcommands::{has_module, has_package};

/// Runners a gate environment may be asked to hold.
pub const RUNNERS: [&str; 6] = ["pytest", "mypy", "nose2", "ruff", "coverage", LIBRARY];

/// The runner that is a library `setup.py` imports: it has no command.
pub const LIBRARY: &str = "setuptools";

const FILE: &str = "runners";

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|data| data.is_symlink())
}

fn names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|line| RUNNERS.contains(line))
        .map(str::to_owned)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Runner names in the deps folder's `runners` file: sorted, unique; none if missing or a link.
pub fn wanted(deps: &Path) -> Vec<String> {
    let file = deps.join(FILE);
    if is_link(&file) {
        return Vec::new();
    }
    fs::read_to_string(file).map(|text| names(&text)).unwrap_or_default()
}

/// Adds a runner of `RUNNERS` to the deps folder's `runners` file.
pub fn want(deps: &Path, runner: &str) -> Result<(), String> {
    if !RUNNERS.contains(&runner) {
        return Err(format!("not a known runner: {runner}"));
    }
    let file = deps.join(FILE);
    if is_link(&file) {
        return Err("the runners file is a link".to_owned());
    }
    fs::create_dir_all(deps).map_err(|error| error.to_string())?;
    let mut all = wanted(deps);
    all.push(runner.to_owned());
    all.sort();
    all.dedup();
    fs::write(file, all.join("\n") + "\n").map_err(|error| error.to_string())
}

/// The runner a command segment runs itself: its first word; for python the word after `-m`, or setuptools for `setup.py`.
fn run_by(segment: &str) -> Option<&str> {
    let mut words = segment.split_whitespace();
    let first = words.next()?;
    if matches!(first, "python" | "python3") {
        let setup = |word: &str| word == "setup.py" || word.ends_with("/setup.py");
        let found = words.find(|word| *word == "-m" || setup(word))?;
        return if found == "-m" { words.next() } else { Some(LIBRARY) };
    }
    Some(first)
}

fn runners_run_by(script: &str) -> impl Iterator<Item = &'static str> {
    script
        .split([';', '&', '|', '(', ')', '\n'])
        .filter_map(run_by)
        .filter_map(|word| RUNNERS.iter().find(|runner| **runner == word))
        .copied()
}

fn holds(venv: &Path, runner: &str) -> bool {
    if runner == LIBRARY {
        return has_package(venv, runner);
    }
    venv.join("bin").join(runner).is_file() || has_module(venv, runner)
}

/// The first runner the step script runs itself that `venv` holds neither as a command nor as a module.
pub fn missing_runner(script: &str, venv: &Path) -> Option<&'static str> {
    runners_run_by(script).find(|runner| !holds(venv, runner))
}

/// The runners of `RUNNERS` that the step scripts run themselves: sorted, unique.
pub fn named_by<'a>(scripts: impl IntoIterator<Item = &'a str>) -> Vec<&'static str> {
    let mut named: Vec<_> = scripts.into_iter().flat_map(runners_run_by).collect();
    named.sort_unstable();
    named.dedup();
    named
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::path::PathBuf;

    struct Temp(PathBuf);

    impl Temp {
        fn new(test: &str) -> io::Result<Self> {
            let name = format!("kapel-envrunners-{}-{test}", std::process::id());
            let root = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(&root.0)?;
            Ok(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn wanted_is_sorted_unique_and_only_known_names() -> io::Result<()> {
        let temp = Temp::new("wanted")?;
        assert!(wanted(&temp.0).is_empty());
        fs::write(temp.0.join(FILE), "pytest\nbogus\nmypy\npytest\n")?;
        assert_eq!(wanted(&temp.0), ["mypy", "pytest"]);
        Ok(())
    }

    #[test]
    fn want_adds_names_and_creates_the_folder() -> io::Result<()> {
        let temp = Temp::new("want")?;
        let deps = temp.0.join("deps");
        assert_eq!(want(&deps, "pytest"), Ok(()));
        assert_eq!(want(&deps, "nose2"), Ok(()));
        assert_eq!(want(&deps, "pytest"), Ok(()));
        assert_eq!(wanted(&deps), ["nose2", "pytest"]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    #[cfg(unix)]
    fn want_refuses_another_name_and_a_link() -> io::Result<()> {
        let temp = Temp::new("refuse")?;
        assert!(want(&temp.0, "rm").is_err());
        assert!(!temp.0.join(FILE).exists());
        let target = temp.0.join("target");
        fs::write(&target, "mypy\n")?;
        std::os::unix::fs::symlink(&target, temp.0.join(FILE))?;
        assert!(want(&temp.0, "pytest").is_err());
        assert!(wanted(&temp.0).is_empty());
        assert_eq!(fs::read_to_string(&target)?, "mypy\n");
        Ok(())
    }

    #[test]
    fn a_runner_run_by_the_script_and_absent_is_missing() {
        let venv = Path::new("/nonexistent-venv");
        assert_eq!(missing_runner("pytest -q", venv), Some("pytest"));
        assert_eq!(missing_runner("cd x\nmypy src", venv), Some("mypy"));
        assert_eq!(missing_runner("make && (nose2 -v)", venv), Some("nose2"));
        assert_eq!(missing_runner("ruff check .", venv), Some("ruff"));
        assert_eq!(missing_runner("a | b; mypy x; pytest", venv), Some("mypy"));
    }

    #[test]
    fn a_step_that_runs_setup_py_needs_setuptools_until_the_environment_holds_it() -> io::Result<()> {
        let temp = Temp::new("setuptools")?;
        let scripts = [
            "python3 setup.py -q sdist",
            "cd x && python ./setup.py build",
            "python -m setuptools",
        ];
        for script in scripts {
            assert_eq!(missing_runner(script, &temp.0), Some("setuptools"), "{script}");
        }
        assert_eq!(named_by(["cat setup.py", "python tool.py setup.py.bak"]), [""; 0]);
        let package = temp.0.join("lib/python3.12/site-packages/setuptools");
        fs::create_dir_all(&package)?;
        fs::write(package.join("__init__.py"), "")?;
        for script in scripts {
            assert_eq!(missing_runner(script, &temp.0), None, "{script}");
        }
        fs::create_dir_all(temp.0.join("bin"))?;
        fs::write(temp.0.join("bin/python"), "")?;
        assert_eq!(crate::envcommands::give_commands(&temp.0), Ok(()));
        assert!(!temp.0.join("bin/setuptools").exists());
        Ok(())
    }

    #[test]
    fn python_dash_m_counts_and_arguments_do_not() {
        let venv = Path::new("/nonexistent-venv");
        assert_eq!(missing_runner("python3 -m pytest", venv), Some("pytest"));
        assert_eq!(missing_runner("python -u -m mypy .", venv), Some("mypy"));
        assert_eq!(missing_runner("grep pytest x", venv), None);
        assert_eq!(missing_runner("python pytest.py", venv), None);
        assert_eq!(missing_runner("echo a; ls mypy", venv), None);
    }

    #[test]
    fn the_runners_the_scripts_run_are_named() {
        assert_eq!(
            named_by(["python3 -m pytest", "ruff check .", "mypy src"]),
            ["mypy", "pytest", "ruff"]
        );
        assert!(named_by(["grep pytest x", "python pytest.py"]).is_empty());
    }

    #[test]
    fn a_runner_whose_module_is_in_the_environment_is_not_missing() -> io::Result<()> {
        let temp = Temp::new("module")?;
        let module = temp.0.join("lib/python3.12/site-packages/coverage");
        fs::create_dir_all(&module)?;
        assert_eq!(missing_runner("coverage run x", &temp.0), Some("coverage"));
        fs::write(module.join("__main__.py"), "")?;
        assert_eq!(missing_runner("coverage run x", &temp.0), None);
        assert_eq!(missing_runner("python -m coverage run x", &temp.0), None);
        Ok(())
    }

    #[test]
    fn an_installed_runner_is_not_missing() -> io::Result<()> {
        let temp = Temp::new("present")?;
        fs::create_dir_all(temp.0.join("bin"))?;
        fs::write(temp.0.join("bin/pytest"), "")?;
        assert_eq!(missing_runner("pytest; nose2", &temp.0), Some("nose2"));
        assert_eq!(missing_runner("pytest", &temp.0), None);
        fs::create_dir_all(temp.0.join("bin/mypy"))?;
        assert_eq!(missing_runner("mypy", &temp.0), Some("mypy"));
        Ok(())
    }
}
