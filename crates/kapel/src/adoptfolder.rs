//! An ordinary repository is prepared to be added as an existing project (R-111).

use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

use kapel_journal::Recorded;
use kapel_plan::parse_plan;
use kapel_project::registry::registry;

use crate::projectfiles::load_project;
use crate::remoteclone::core_git;
use crate::seedfolder::seed;

/// [`adopt`], but a folder without project files whose name the registry of `events` holds is
/// refused first, so nothing is written to it.
pub fn adopt_unregistered(folder: &Path, events: &[Recorded]) -> Result<bool, String> {
    if let Ok(own) = folder.canonicalize()
        && !own.join(".kapel/project.toml").exists()
        && let Some(name) = own.file_name()
        && registry(events)
            .iter()
            .any(|old| name.to_str() == Some(old.card.name.as_str()))
    {
        return Err("a project of this name is already registered".to_owned());
    }
    adopt(folder)
}

/// Gives the repository at `folder` its project files in one commit: `true` when it did, `false`
/// for a folder that is a Kapel project already. A refusal comes before anything is written.
pub fn adopt(folder: &Path) -> Result<bool, String> {
    let Some((own, name)) = check_adoptable(folder)? else {
        return Ok(false);
    };
    seed(&own, &name)?;
    Ok(true)
}

/// The checks [`adopt`] makes before it writes; it only reads. Gives the folder and the project
/// name to seed, `None` for a folder that is a Kapel project already.
pub fn check_adoptable(folder: &Path) -> Result<Option<(PathBuf, String)>, String> {
    if !folder.is_dir() {
        return Err("this is not a folder".to_owned());
    }
    let own = folder
        .canonicalize()
        .map_err(|error| format!("cannot open the folder: {error}"))?;
    if own.join(".kapel/project.toml").exists() {
        return match load_project(&own) {
            Ok(_) => Ok(None),
            Err(error) => Err(without_folder(&error, &own)),
        };
    }
    let name = own.file_name().map(|name| name.to_string_lossy().into_owned());
    let name = name.unwrap_or_default();
    if name.trim().is_empty() || name.starts_with('-') {
        return Err("the folder name cannot be a project name".to_owned());
    }
    check_repository(&own)?;
    Ok(Some((own, name)))
}

fn without_folder(error: &str, own: &Path) -> String {
    let folder = own.display().to_string();
    let inside = format!("{folder}{MAIN_SEPARATOR_STR}");
    error.replace(&inside, "").replace(&folder, "the folder")
}

/// What `seed` needs of a repository that has code already; it only reads.
fn check_repository(own: &Path) -> Result<(), String> {
    let Ok(top) = core_git(own, &["rev-parse", "--show-toplevel"]) else {
        return Err("the folder is not a git repository".to_owned());
    };
    if Path::new(String::from_utf8_lossy(&top).trim())
        .canonicalize()
        .ok()
        .as_deref()
        != Some(own)
    {
        return Err("the folder is inside another git repository".to_owned());
    }
    let on_branch = core_git(own, &["symbolic-ref", "-q", "HEAD"]).is_ok();
    if !on_branch {
        return Err("the repository has a detached HEAD, switch to a branch".to_owned());
    }
    if core_git(own, &["rev-parse", "--verify", "-q", "HEAD"]).is_err() {
        return Err("the repository has no commit yet".to_owned());
    }
    for path in [".gitignore", "plan/plan.toml", "docs/requirements.md"] {
        let listed = core_git(own, &["status", "--porcelain", "--ignored", "-uall", "--", path])?;
        if !listed.is_empty() {
            return Err(format!("{path} has uncommitted changes"));
        }
    }
    let plan = own.join("plan/plan.toml");
    if plan.exists()
        && std::fs::read_to_string(plan)
            .ok()
            .and_then(|text| parse_plan(&text).ok())
            .is_none()
    {
        return Err("the existing plan/plan.toml is not a Kapel plan".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seedfolder::AS_KAPEL;
    use crate::testdir::TestDir;
    use crate::wire_projectcli::register;
    use kapel_core::channel::UnixListener;
    use kapel_project::card::ProjectKind;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn git(folder: &Path, args: &[&str]) -> Result<String, String> {
        core_git(folder, args).map(|out| String::from_utf8_lossy(&out).trim().to_owned())
    }

    fn commit(dir: &Path, path: &str, text: &str) -> Outcome {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().ok_or("no parent")?)?;
        std::fs::write(at, text)?;
        git(dir, &["add", "-A"])?;
        git(dir, &[&AS_KAPEL[..], &["commit", "-q", "-m", "x"]].concat())?;
        Ok(())
    }

    fn repository(name: &str) -> Result<TestDir, Box<dyn std::error::Error>> {
        let dir = TestDir::new("kapel-adoptfolder", name)?;
        git(&dir, &["init", "-q", "-b", "trunk"])?;
        commit(&dir, "src/code.txt", "code\n")?;
        Ok(dir)
    }

    /// The refusal is the expected sentence, and the files and the history stay as they were.
    fn refused(dir: &Path, reason: &str) -> Outcome {
        let state = || {
            let history = git(dir, &["log", "--all", "--format=%H"]).ok();
            let status = git(dir, &["status", "--porcelain", "--ignored", "-uall"]).ok();
            let made = [".kapel/units", "plan", "docs", ".gitignore"].map(|path| dir.join(path).exists());
            (history, status, made)
        };
        let before = state();
        let error = adopt(dir).err().ok_or("not refused")?;
        assert!(error.contains(reason) && error.len() < 90, "{error}");
        assert_eq!(state(), before);
        Ok(())
    }

    #[test]
    fn an_ordinary_repository_gets_the_files_in_one_commit() -> Outcome {
        let dir = repository("ordinary")?;
        assert_eq!(adopt(&dir), Ok(true));
        let loaded = load_project(&dir)?;
        assert_eq!(
            Some(loaded.file.name.as_str()),
            dir.file_name().and_then(|name| name.to_str())
        );
        assert_eq!(loaded.file.main_branch, "trunk");
        assert_eq!(git(&dir, &["rev-list", "--count", "HEAD"])?, "2");
        assert_eq!(git(&dir, &["diff", "--name-only", "HEAD~1", "--", "src"])?, "");
        assert_eq!(git(&dir, &["status", "--porcelain"])?, "");
        assert_eq!(adopt(&dir), Ok(false));
        assert_eq!(git(&dir, &["rev-list", "--count", "HEAD"])?, "2");
        std::fs::remove_file(dir.join("docs/requirements.md"))?;
        let error = adopt(&dir).err().ok_or("not refused")?;
        assert!(error.starts_with("docs"), "{error}");
        Ok(())
    }

    #[test]
    fn what_is_not_the_top_of_a_committed_repository_is_refused() -> Outcome {
        let dir = TestDir::new("kapel-adoptfolder", "bare")?;
        refused(&dir.join("absent"), "not a folder")?;
        refused(&dir, "not a git repository")?;
        git(&dir, &["init", "-q", "-b", "main"])?;
        refused(&dir, "no commit yet")?;
        let outer = repository("outer")?;
        refused(&outer.join("src"), "inside another git repository")?;
        git(&outer, &["checkout", "-q", "--detach"])?;
        refused(&outer, "detached HEAD")
    }

    #[test]
    fn uncommitted_project_files_and_a_foreign_plan_are_refused() -> Outcome {
        for path in [".gitignore", "plan/plan.toml", "docs/requirements.md"] {
            let dir = repository("dirty")?;
            commit(&dir, path, "wave = 1\n")?;
            std::fs::write(dir.join(path), "wave = 2\n")?;
            refused(&dir, "uncommitted changes")?;
        }
        let dir = repository("foreign")?;
        commit(&dir, "plan/plan.toml", "steps = []\n")?;
        refused(&dir, "not a Kapel plan")
    }

    #[test]
    fn register_refuses_before_the_running_core_is_asked() -> Outcome {
        let dir = repository("running")?;
        std::fs::write(dir.join(".gitignore"), "target\n")?;
        let beside = TestDir::new("kapel-adoptfolder", "socket")?;
        let (journal, socket) = (beside.join("j.jsonl"), beside.join("s.sock"));
        let listener = UnixListener::bind(&socket)?;
        listener.set_nonblocking(true)?;
        let answer = register(&journal, &socket, &dir, ProjectKind::Existing);
        assert_eq!(answer, Err(".gitignore has uncommitted changes".to_owned()));
        assert!(listener.accept().is_err(), "the core was reached");
        assert!(!journal.exists() && !dir.join(".kapel").exists());
        Ok(())
    }
}
