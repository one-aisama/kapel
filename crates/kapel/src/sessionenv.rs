//! The program of a local session that starts with the project's prepared dependencies (R-077, R-057).

use crate::hostprep::Prepare;
use kapel_runs::{host::Host, sessiondeps};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Whether the folder holds a dependency list a session would need prepared; only on Linux.
pub(crate) fn declares(folder: &Path) -> bool {
    cfg!(target_os = "linux")
        && ["requirements.txt", "pyproject.toml", "package.json"]
            .iter()
            .any(|name| folder.join(name).is_file())
}

/// The job that installs the dependencies of `folder` off the core turn and gives the program to start.
pub(crate) fn job(folder: PathBuf, project: String, program: String, args: Vec<String>) -> Prepare {
    Box::new(move || {
        let vars = sessiondeps::prepare(&folder, &project, &Host::from_env());
        Ok(with_vars(vars, &folder, program, args))
    })
}

/// `env` with the variables before the program; the program as it is if none, and the reason
/// on the error output if the install failed.
fn with_vars(
    vars: Result<Vec<(String, OsString)>, String>,
    folder: &Path,
    program: String,
    args: Vec<String>,
) -> (String, Vec<String>) {
    let vars = vars.unwrap_or_else(|reason| {
        eprintln!("kapel: session dependencies: {reason}");
        Vec::new()
    });
    let core = std::env::var_os("PATH").unwrap_or_default();
    // The folder is writable by the agent: the program is the one the core finds, not one found there.
    let Some(program) = resolve(&program, &core).filter(|_| !vars.is_empty()) else {
        return (program, args);
    };
    let words = vars.into_iter().map(|(name, value)| {
        let value = if name == "PATH" {
            behind(&value, &core, folder)
        } else {
            value
        };
        format!("{name}={}", value.to_string_lossy())
    });
    ("env".to_owned(), words.chain([program]).chain(args).collect())
}

/// The absolute path of `program` in the `core` search path.
fn resolve(program: &str, core: &OsStr) -> Option<String> {
    let found = std::env::split_paths(core)
        .map(|dir| dir.join(program))
        .find(|file| file.is_file());
    found
        .or_else(|| Path::new(program).is_absolute().then(|| program.into()))?
        .to_str()
        .map(str::to_owned)
}

/// The search path `value` with the entries inside `folder` moved behind the entries of the core.
fn behind(value: &OsStr, core: &OsStr, folder: &Path) -> OsString {
    let (inside, outside): (Vec<_>, Vec<_>) = std::env::split_paths(value)
        .filter(|dir| !std::env::split_paths(core).any(|same| same == *dir))
        .partition(|dir| dir.starts_with(folder));
    let all = outside.into_iter().chain(std::env::split_paths(core)).chain(inside);
    std::env::join_paths(all).unwrap_or_else(|_| value.to_owned())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::process::Command;

    /// Runs the stand-in claude, a script that prints its argument and `$MARK`, as `with_vars` starts it.
    fn started(vars: Result<Vec<(String, OsString)>, String>) -> std::io::Result<String> {
        let stand_in = vec![
            "-c".to_owned(),
            "echo \"$1 $MARK\"".to_owned(),
            "sh".to_owned(),
            "arg".to_owned(),
        ];
        let (program, args) = with_vars(vars, Path::new("/unit"), "sh".to_owned(), stand_in);
        let output = Command::new(program).args(args).env_remove("MARK").output()?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    #[test]
    fn the_stand_in_sees_the_prepared_variables_and_a_failed_install_starts_as_today() -> std::io::Result<()> {
        assert_eq!(started(Ok(vec![("MARK".into(), "venv".into())]))?, "arg venv");
        assert_eq!(started(Ok(Vec::new()))?, "arg");
        assert_eq!(started(Err("no store".into()))?, "arg");
        Ok(())
    }

    #[test]
    fn a_claude_in_the_folder_is_not_the_program_that_starts() -> std::io::Result<()> {
        let folder = Path::new("/unit");
        let path = std::env::join_paths(["/unit/node_modules/.bin", "/venv/bin"]).map_err(std::io::Error::other)?;
        let vars = Ok(vec![("PATH".to_owned(), path)]);
        let (program, args) = with_vars(vars, folder, "sh".to_owned(), Vec::new());
        let word = args
            .iter()
            .find_map(|word| word.strip_prefix("PATH="))
            .unwrap_or_default();
        let dirs: Vec<_> = std::env::split_paths(word).collect();
        assert_eq!(program, "env");
        assert!(args.last().is_some_and(|last| Path::new(last).is_absolute()));
        assert_eq!(dirs.last(), Some(&PathBuf::from("/unit/node_modules/.bin")));
        assert_eq!(dirs.first(), Some(&PathBuf::from("/venv/bin")));
        Ok(())
    }

    #[test]
    fn only_a_folder_with_a_dependency_list_declares() -> std::io::Result<()> {
        let folder = std::env::temp_dir().join(format!("kapel-sessionenv-{}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        assert!(!declares(&folder));
        std::fs::write(folder.join("package.json"), "{}")?;
        assert_eq!(declares(&folder), cfg!(target_os = "linux"));
        std::fs::remove_dir_all(&folder)
    }
}
