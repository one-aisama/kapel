//! The program's commit of an existing project holds only the Kapel files (R-111).

use std::path::Path;

use kapel_journal::Recorded;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;

use crate::projectfiles::read_local;
use crate::remoteclone::core_git;
use crate::seedfolder::AS_KAPEL;
use crate::stepattempt::UNITS_EXCLUDE;

/// The changed paths a commit left out, each with whether it is new (else modified).
pub(crate) type LeftOut = Vec<(String, bool)>;

/// The pathspecs of the Kapel files, when `repo` is an existing project the program added; else nothing.
pub(crate) fn kapel_files(repo: &Path, events: &[Recorded]) -> Result<Option<[String; 4]>, String> {
    let created = || {
        events
            .iter()
            .map(Recorded::event)
            .filter(|e| e.kind == "project_created")
    };
    if created().next().is_none() {
        return Ok(None);
    }
    let (_, file) = read_local(repo)?;
    let existing = registry(events)
        .iter()
        .any(|found| found.card.name == file.name && found.card.kind == ProjectKind::Existing);
    if !existing || !created().any(|e| e.project == file.name) {
        return Ok(None);
    }
    let paths = [".kapel", &file.requirements, &file.plan, ".gitignore"];
    Ok(Some(paths.map(|path| format!(":(literal){path}"))))
}

/// The changed paths under `specs` (all with none), each with its two status letters.
fn status(repo: &Path, specs: &[&str]) -> Result<Vec<(String, String)>, String> {
    let args = ["status", "--porcelain", "-z", "-uall", "--no-renames", "--"];
    let out = core_git(repo, &[&args[..], specs].concat())?;
    let text = String::from_utf8_lossy(&out);
    let entries = text
        .split_terminator('\0')
        .filter_map(|entry| entry.split_at_checked(3));
    Ok(entries.map(|(xy, path)| (xy.to_owned(), path.to_owned())).collect())
}

/// Commits the changes under `kept` but not under `excluded`; what else is changed or staged stays as it is.
pub(crate) fn commit_only(repo: &Path, kept: &[String], excluded: &[String]) -> Result<LeftOut, String> {
    let mut specs: Vec<&str> = kept.iter().chain(excluded).map(String::as_str).collect();
    specs.push(UNITS_EXCLUDE);
    let ours = status(repo, &specs)?;
    let left = status(repo, &[UNITS_EXCLUDE])?
        .into_iter()
        .filter(|entry| !ours.contains(entry))
        .map(|(xy, path)| {
            let new = xy.starts_with('?') || xy.starts_with('A');
            (path, new)
        })
        .collect();
    let literal = |path: &str| format!(":(literal){path}");
    // A change that is wholly staged has nothing to add, and `add` refuses a staged deletion.
    let unstaged: Vec<String> = ours
        .iter()
        .filter(|(xy, _)| xy.as_bytes().get(1) != Some(&b' '))
        .map(|(_, path)| literal(path))
        .collect();
    if !unstaged.is_empty() {
        let unstaged: Vec<&str> = unstaged.iter().map(String::as_str).collect();
        core_git(repo, &[&["add", "-A", "--"][..], &unstaged].concat())?;
    }
    // With no path `commit` would take all that is staged.
    let args = ["diff", "--cached", "--name-only", "-z", "--no-renames", "--"];
    let out = core_git(repo, &[&args[..], &specs].concat())?;
    let staged: Vec<String> = String::from_utf8_lossy(&out)
        .split_terminator('\0')
        .map(literal)
        .collect();
    if !staged.is_empty() {
        let staged: Vec<&str> = staged.iter().map(String::as_str).collect();
        let commit = ["commit", "-q", "-m", "Kapel step files", "--"];
        core_git(repo, &[&AS_KAPEL[..], &commit, &staged].concat())?;
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stepattempt::commit_folder;
    use crate::wire_register::register_event;
    use crate::wire_steps::tests::Dir;
    use kapel_journal::{Journal, Who, read_all};
    use kapel_model::Role;
    use serde_json::json;

    #[test]
    fn only_an_existing_project_leaves_the_owners_files_out() -> Result<(), Box<dyn std::error::Error>> {
        for kind in [ProjectKind::Existing, ProjectKind::New] {
            let dir = Dir::new(&format!("existing-commit-{kind:?}"))?;
            core_git(&dir.0, &["init", "-q", "-b", "main"])?;
            std::fs::write(dir.0.join("source.rs"), "old")?;
            commit_folder(&dir.0, &[])?;
            let path = dir.0.join(".git/test-journal.jsonl");
            let mut journal = Journal::open(&path)?;
            let who = Who {
                role: Role::Owner,
                session: None,
                env: None,
                model: None,
            };
            let (_, registered) = register_event(&[], "demo", kind, who)?.ok_or("registered")?;
            journal.append(registered)?;
            let created = json!({"seq": 0, "kind": "project_created", "project": "demo", "who": {"role": "owner"}});
            journal.append(serde_json::from_value(created)?)?;
            for name in ["source.rs", "added.rs", "plan.toml"] {
                std::fs::write(dir.0.join(name), "wave = 2")?;
            }
            core_git(&dir.0, &["add", "added.rs"])?;
            let left = commit_folder(&dir.0, &read_all(&path)?.events)?;
            let status = String::from_utf8(core_git(&dir.0, &["status", "--porcelain", "-uall"])?)?;
            if kind == ProjectKind::New {
                assert!(left.is_empty() && status.is_empty(), "{left:?} {status}");
                continue;
            }
            assert_eq!(left, [("added.rs".to_owned(), true), ("source.rs".to_owned(), false)]);
            assert_eq!(status, "A  added.rs\n M source.rs\n");
        }
        Ok(())
    }

    #[test]
    fn unit_folders_stay_out_of_the_commit_of_an_existing_project() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir::new("existing-unit-folders")?;
        core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        let nested = dir.0.join(".kapel/units/U-002");
        std::fs::create_dir_all(&nested)?;
        core_git(&nested, &["init", "-q", "-b", "main"])?;
        let identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
        core_git(
            &nested,
            &[&identity[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat(),
        )?;
        std::fs::create_dir_all(dir.0.join(".kapel/units/U-001"))?;
        std::fs::write(dir.0.join(".kapel/units/U-001/x"), "x")?;
        std::fs::write(dir.0.join(".kapel/units/U-001.base"), "base")?;
        std::fs::create_dir_all(dir.0.join(".kapel/rules"))?;
        std::fs::write(dir.0.join(".kapel/rules/a.toml"), "a")?;
        std::fs::write(dir.0.join(".git/info/exclude"), "")?;
        let left = commit_only(&dir.0, &[":(literal).kapel".to_owned()], &[])?;
        let files = String::from_utf8(core_git(&dir.0, &["ls-tree", "-r", "--name-only", "HEAD"])?)?;
        assert!(files.contains("rules/a.toml\n") && !files.contains("units"), "{files}");
        assert!(left.iter().all(|(path, _)| !path.contains("units")), "{left:?}");
        Ok(())
    }
}
