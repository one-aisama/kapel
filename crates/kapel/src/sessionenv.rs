//! The program of a local session that starts with the project's prepared dependencies (R-077, R-057).

use crate::hostprep::Prepare;
use kapel_runs::{host::Host, sessiondeps};
use std::ffi::OsString;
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
        Ok(with_vars(vars, program, args))
    })
}

/// `env` with the variables before the program; the program as it is if none, and the reason
/// on the error output if the install failed.
fn with_vars(
    vars: Result<Vec<(String, OsString)>, String>,
    program: String,
    args: Vec<String>,
) -> (String, Vec<String>) {
    let vars = vars.unwrap_or_else(|reason| {
        eprintln!("kapel: session dependencies: {reason}");
        Vec::new()
    });
    if vars.is_empty() {
        return (program, args);
    }
    let words = vars
        .into_iter()
        .map(|(name, value)| format!("{name}={}", value.to_string_lossy()));
    ("env".to_owned(), words.chain([program]).chain(args).collect())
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
        let (program, args) = with_vars(vars, "sh".to_owned(), stand_in);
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
    fn only_a_folder_with_a_dependency_list_declares() -> std::io::Result<()> {
        let folder = std::env::temp_dir().join(format!("kapel-sessionenv-{}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        assert!(!declares(&folder));
        std::fs::write(folder.join("package.json"), "{}")?;
        assert_eq!(declares(&folder), cfg!(target_os = "linux"));
        std::fs::remove_dir_all(&folder)
    }
}
