//! The folder of a new project gets its files and a repository (R-142, R-023).

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

use kapel_gate::required::system_name;
use kapel_project::projectseed::seed_files;

use crate::localos::local_os;
use crate::remoteclone::core_git;

/// The git settings of a commit by Kapel: it needs no git config and runs no hooks.
pub(crate) const AS_KAPEL: [&str; 8] = [
    "-c",
    "user.name=Kapel",
    "-c",
    "user.email=kapel@localhost",
    "-c",
    "commit.gpgsign=false",
    "-c",
    "core.hooksPath=/dev/null",
];

/// Writes the files of a new project into the existing `folder` and commits only them; a folder that
/// has .kapel/project.toml is left as it is.
pub fn seed(folder: &Path, name: &str) -> Result<(), String> {
    if folder.join(".kapel/project.toml").symlink_metadata().is_ok() {
        return Ok(());
    }
    if !folder.join(".git").exists() {
        core_git(folder, &["init", "-q", "-b", "main"])?;
    }
    let head = core_git(folder, &["symbolic-ref", "--short", "HEAD"])?;
    let branch = String::from_utf8(head).map_err(|error| format!("branch name: {error}"))?;
    let mut written = Vec::new();
    // The project file is the first of the list and is written last: a failed call can be repeated.
    for (path, text) in seed_files(name, branch.trim(), system_name(local_os()))
        .into_iter()
        .rev()
    {
        if write_missing(&folder.join(path), path, &text).map_err(|error| format!("{path}: {error}"))? {
            written.push(path);
        }
    }
    // Forced: an ignore rule of the repository must not keep a project file out of it.
    let add = [&["add", "-f", "--"][..], &written].concat();
    core_git(folder, &add)?;
    let commit = [
        &AS_KAPEL[..],
        &["commit", "-q", "-m", "Kapel project files", "--"],
        &written,
    ]
    .concat();
    core_git(folder, &commit).map(drop)
}

/// Creates the file with `text`; an existing one is kept, only .gitignore gets the line it lacks.
/// Tells whether anything was written.
fn write_missing(at: &Path, path: &str, text: &str) -> std::io::Result<bool> {
    if let Some(parent) = at.parent() {
        std::fs::create_dir_all(parent)?;
    }
    match OpenOptions::new().write(true).create_new(true).open(at) {
        Ok(mut file) => file.write_all(text.as_bytes()).map(|()| true),
        Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(error),
        Err(_) if path != ".gitignore" => Ok(false),
        Err(_) => {
            let old = std::fs::read(at)?;
            let line = text.trim_end().as_bytes();
            if old.split(|byte| *byte == b'\n').any(|has| has.trim_ascii_end() == line) {
                return Ok(false);
            }
            let gap = if old.is_empty() || old.ends_with(b"\n") {
                ""
            } else {
                "\n"
            };
            let mut file = OpenOptions::new().append(true).open(at)?;
            file.write_all(format!("{gap}{text}").as_bytes()).map(|()| true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projectfiles::load_project;
    use crate::testdir::TestDir;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn git(folder: &Path, args: &[&str]) -> Result<String, String> {
        core_git(folder, args).map(|out| String::from_utf8_lossy(&out).trim().to_owned())
    }

    #[test]
    fn an_empty_folder_becomes_a_project_and_a_second_call_changes_nothing() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "empty")?;
        seed(&dir, "demo")?;
        let loaded = load_project(&dir)?;
        assert_eq!(loaded.file.name, "demo");
        assert_eq!(loaded.file.main_branch, "main");
        assert_eq!(loaded.file.required_systems, [system_name(local_os())]);
        assert_eq!(git(&dir, &["rev-list", "--count", "main"])?, "1");
        assert_eq!(git(&dir, &["status", "--porcelain"])?, "");
        let head = git(&dir, &["rev-parse", "HEAD"])?;
        seed(&dir, "other")?;
        assert_eq!(git(&dir, &["rev-parse", "HEAD"])?, head);
        assert_eq!(git(&dir, &["status", "--porcelain"])?, "");
        assert_eq!(load_project(&dir)?.file.name, "demo");
        Ok(())
    }

    #[test]
    fn a_repository_keeps_its_branch_files_and_uncommitted_work() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "own")?;
        git(&dir, &["init", "-q", "-b", "trunk"])?;
        std::fs::create_dir(dir.join("docs"))?;
        std::fs::write(dir.join("docs/requirements.md"), "own\n")?;
        std::fs::write(dir.join(".gitignore"), "target/")?;
        std::fs::write(dir.join("staged.txt"), "x")?;
        git(&dir, &["add", "staged.txt"])?;
        seed(&dir, "demo")?;
        let loaded = load_project(&dir)?;
        assert_eq!(loaded.file.main_branch, "trunk");
        assert_eq!(loaded.requirements, "own\n");
        let ignored = std::fs::read_to_string(dir.join(".gitignore"))?;
        assert_eq!(ignored, "target/\n.kapel/units/\n");
        let committed = git(&dir, &["ls-tree", "-r", "--name-only", "trunk"])?;
        assert_eq!(committed, ".gitignore\n.kapel/project.toml\nplan/plan.toml");
        let left = git(&dir, &["status", "--porcelain"])?;
        assert_eq!(left, "A  staged.txt\n?? docs/");
        Ok(())
    }
}
