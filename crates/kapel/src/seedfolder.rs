//! The folder of a new project gets its files and a repository (R-142, R-023).

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::Path;

use kapel_gate::required::system_name;
use kapel_project::projectseed::seed_files;

use crate::localos::local_os;
use crate::remoteclone::core_git;
use crate::unitsexclude::keep_units_out;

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

/// Writes the missing files of a new project into the existing `folder` and commits those of them
/// that are untracked or changed; existing files are kept and a committed folder gets no commit.
pub fn seed(folder: &Path, name: &str) -> Result<(), String> {
    fit(folder, name)?;
    if !folder.join(".git").exists() {
        core_git(folder, &["init", "-q", "-b", "main"])?;
    }
    keep_units_out(folder)?;
    let head = core_git(folder, &["symbolic-ref", "--short", "HEAD"])?;
    let branch = String::from_utf8(head).map_err(|error| format!("branch name: {error}"))?;
    let files = seed_files(name, branch.trim(), system_name(local_os()));
    // The project file is the first of the list and is written last: a failed call can be repeated.
    for (path, text) in files.iter().rev() {
        write_missing(&folder.join(path), path, text).map_err(|error| format!("{path}: {error}"))?;
    }
    let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
    // Ignored files are listed too: an ignore rule of the repository must not keep a project file out.
    let status = [&["status", "--porcelain", "--ignored", "-uall", "--"][..], &paths].concat();
    let listed = core_git(folder, &status)?;
    let listed = String::from_utf8(listed).map_err(|error| format!("status: {error}"))?;
    let changed: Vec<&str> = listed.lines().filter_map(|line| line.get(3..)).collect();
    if changed.is_empty() {
        return Ok(());
    }
    core_git(folder, &[&["add", "-f", "--"][..], &changed].concat())?;
    let commit = [
        &AS_KAPEL[..],
        &["commit", "-q", "-m", "Kapel project files", "--"],
        &changed,
    ]
    .concat();
    core_git(folder, &commit).map(drop)
}

/// Refuses with a reason what cannot be seeded, before git changes anything: a blank name or one
/// starting with a dash, a folder inside another repository, a detached HEAD, a branch starting with a dash.
pub fn fit(folder: &Path, name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("the project name is blank".to_owned());
    }
    if name.starts_with('-') {
        return Err(format!("the project name \"{name}\" starts with a dash"));
    }
    let exists = folder.is_dir();
    let near = folder.ancestors().find(|path| path.is_dir()).unwrap_or(folder);
    let Ok(top) = core_git(near, &["rev-parse", "--show-toplevel"]) else {
        return Ok(());
    };
    let top = String::from_utf8_lossy(&top);
    let own = near
        .canonicalize()
        .map_err(|error| format!("{}: {error}", near.display()))?;
    if !exists || Path::new(top.trim()).canonicalize().ok() != Some(own) {
        return Err(format!("the folder is inside another git repository ({})", top.trim()));
    }
    let branch = core_git(folder, &["symbolic-ref", "-q", "--short", "HEAD"]);
    let Ok(branch) = branch else {
        let committed = core_git(folder, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok();
        return if committed {
            Err("the repository has a detached HEAD, switch to a branch".to_owned())
        } else {
            Ok(())
        };
    };
    if branch.starts_with(b"-") {
        return Err("the current branch name starts with a dash".to_owned());
    }
    Ok(())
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
        let expected = [
            ".gitignore",
            ".kapel/project.toml",
            "docs/decisions/0000-template.md",
            "docs/requirements.md",
            "docs/samples/performance-requirement.md",
            "plan/plan.toml",
        ]
        .join("\n");
        assert_eq!(committed, expected);
        let left = git(&dir, &["status", "--porcelain"])?;
        assert_eq!(left, "A  staged.txt");
        Ok(())
    }

    fn count(dir: &Path) -> Result<String, String> {
        git(dir, &["rev-list", "--count", "HEAD"])
    }

    #[test]
    fn a_folder_with_only_the_project_file_gets_the_rest_in_one_commit() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "half")?;
        let files = seed_files("demo", "main", system_name(local_os()));
        let (path, text) = &files[0];
        std::fs::create_dir_all(dir.join(path).parent().ok_or("no parent")?)?;
        std::fs::write(dir.join(path), text)?;
        seed(&dir, "demo")?;
        assert!(dir.join("plan/plan.toml").is_file());
        assert!(dir.join("docs/requirements.md").is_file());
        assert_eq!(count(&dir)?, "1");
        assert_eq!(git(&dir, &["status", "--porcelain"])?, "");
        Ok(())
    }

    #[test]
    fn existing_uncommitted_files_get_one_commit_and_a_committed_folder_none() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "plain")?;
        git(&dir, &["init", "-q", "-b", "main"])?;
        for (path, text) in seed_files("demo", "main", system_name(local_os())) {
            std::fs::create_dir_all(dir.join(path).parent().ok_or("no parent")?)?;
            std::fs::write(dir.join(path), text)?;
        }
        seed(&dir, "demo")?;
        assert_eq!(count(&dir)?, "1");
        assert_eq!(git(&dir, &["status", "--porcelain"])?, "");
        seed(&dir, "demo")?;
        assert_eq!(count(&dir)?, "1");
        Ok(())
    }

    fn refused(dir: &Path, name: &str, reason: &str) -> Outcome {
        let error = fit(dir, name).err().ok_or("not refused")?;
        assert!(error.contains(reason), "{error}");
        Ok(())
    }

    fn committed(dir: &Path, branch: &str) -> Result<(), String> {
        git(dir, &["init", "-q", "-b", branch])?;
        git(
            dir,
            &[&AS_KAPEL[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat(),
        )?;
        Ok(())
    }

    #[test]
    fn a_blank_name_and_a_name_with_a_dash_are_refused() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "names")?;
        refused(&dir, " \t", "blank")?;
        refused(&dir, "-x", "dash")
    }

    #[test]
    fn a_folder_inside_another_repository_is_refused_also_when_it_does_not_exist() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "inside")?;
        git(&dir, &["init", "-q", "-b", "main"])?;
        std::fs::create_dir(dir.join("sub"))?;
        refused(&dir.join("sub"), "demo", "another git repository")?;
        refused(&dir.join("new/deeper"), "demo", "another git repository")
    }

    #[test]
    fn a_detached_head_and_a_branch_with_a_dash_are_refused() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "detached")?;
        committed(&dir, "main")?;
        git(&dir, &["checkout", "-q", "--detach"])?;
        refused(&dir, "demo", "detached")?;
        let dashed = TestDir::new("kapel-seedfolder", "dashed")?;
        committed(&dashed, "-odd")?;
        refused(&dashed, "demo", "dash")
    }

    #[test]
    fn empty_folders_and_repositories_are_fit() -> Outcome {
        let dir = TestDir::new("kapel-seedfolder", "fit")?;
        fit(&dir, "demo")?;
        fit(&dir.join("not/yet"), "demo")?;
        git(&dir, &["init", "-q", "-b", "main"])?;
        fit(&dir, "demo")?;
        committed(&dir, "main")?;
        fit(&dir, "demo")?;
        Ok(())
    }
}
