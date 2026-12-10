//! The unit folders of a local run and the base each one was made from (R-015, R-077).

use std::path::{Path, PathBuf};
use std::process::Command;

use kapel_gate::reviewtask::ParentText;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_reqs::doc::Heading;

/// The base of `unit`, from `<units>/<unit>.base`; None when absent or blank.
/// The file lies beside the unit folder, outside the agent's write root, and survives a restart.
pub fn base_of(units: &Path, unit: &str) -> Option<String> {
    let text = std::fs::read_to_string(units.join(format!("{unit}.base"))).ok()?;
    Some(text.trim().to_string()).filter(|base| !base.is_empty())
}

/// The commit at the tip of the main branch of `repo`; None when git fails.
pub fn main_tip(repo: &Path, main_branch: &str) -> Option<String> {
    let spec = format!("refs/heads/{main_branch}^{{commit}}");
    let mut git = Command::new("git");
    git.arg("-C").arg(repo).args(["rev-parse", "--verify", &spec]);
    let output = git.output().ok().filter(|output| output.status.success())?;
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}

/// The folder `<units>/<unit>`: made from the tip of main, or reused with its base for a rework.
pub fn ensure_unit_folder(repo: &Path, units: &Path, unit: &str, main_branch: &str) -> Result<PathBuf, String> {
    let folder = units.join(unit);
    if folder.exists() {
        return match base_of(units, unit) {
            Some(_) => Ok(folder),
            None => Err(format!("unit folder {} has no base file", folder.display())),
        };
    }
    let base = main_tip(repo, main_branch).ok_or_else(|| format!("no tip of branch {main_branch}"))?;
    kapel_wire::unitclone::create_unit_folder(repo, &folder, unit, &base).map_err(|error| error.to_string())?;
    // A half-made folder would fail every later call, so it goes again; the first error is the one told.
    if let Err(error) = finish_unit_folder(units, unit, &folder, base) {
        drop(std::fs::remove_dir_all(&folder));
        return Err(error);
    }
    Ok(folder)
}

/// Sets the git identity of the folder made just now and writes its base file.
fn finish_unit_folder(units: &Path, unit: &str, folder: &Path, base: String) -> Result<(), String> {
    // Git may run in the folder here only because no agent has had it yet.
    // Never run git in an existing folder: an agent can write its git config (R-077).
    for (key, value) in [("user.name", "Kapel executor"), ("user.email", "kapel@localhost")] {
        let mut git = Command::new("git");
        git.arg("-C").arg(folder).args(["config", key, value]);
        let output = git.output().map_err(|error| format!("cannot run git: {error}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!("git config {key} failed: {}: {}", output.status, stderr.trim()));
        }
    }
    let file = units.join(format!("{unit}.base"));
    std::fs::write(&file, base).map_err(|error| format!("cannot write {}: {error}", file.display()))
}

/// The text of a parent `R-NNN` that the current requirements no longer hold.
const REMOVED_REQUIREMENT: &str = "This requirement no longer exists in the current requirements: a new baseline replaced it. Judge the unit against the other parents.";

/// The text of one parent id: a project requirement `R-NNN` (a removed one gets a fixed text), the program's
/// `kapel:R-NNN`, the title of another plan item, or the text of a project code rule; any other id gets a fixed text.
pub fn parent_text(
    id: &str,
    items: &[(String, String)],
    requirements: &str,
    rules: &[(String, String)],
    journal: &[(String, String)],
) -> ParentText {
    let found = |text: String| ParentText {
        id: id.to_string(),
        text,
    };
    if let Some(text) = id
        .starts_with("kapel:")
        .then(|| kapel_reqs::own::own_requirement(id))
        .flatten()
    {
        return found(text);
    }
    let block = kapel_reqs::doc::parse(requirements)
        .into_iter()
        .find(|block| matches!(&block.heading, Heading::Requirement { number, .. } if format!("R-{number:03}") == id));
    if let Some(block) = block {
        return found(block.text);
    }
    let pairs = items.iter().chain(rules).chain(journal);
    let known = pairs.into_iter().find(|(key, _)| key == id);
    if let Some((_, text)) = known {
        return found(text.clone());
    }
    let digits = id.strip_prefix("R-").unwrap_or("");
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        return found(REMOVED_REQUIREMENT.to_string());
    }
    found(format!(
        "No text is known for this parent now ({id}); judge the unit against the other parents."
    ))
}

/// The texts of the parents of the unit's plan item, one per parent id, in the item's order.
/// A start is never refused for a missing parent text.
pub fn parent_texts(
    plan: &PlanFile,
    requirements: &str,
    rules: &[(String, String)],
    journal: &[(String, String)],
    unit: &str,
) -> Vec<ParentText> {
    let item = plan
        .units
        .iter()
        .find(|entry| entry.id == unit)
        .and_then(|entry| plan.items.iter().find(|item| item.id == entry.item));
    let Some(item) = item else {
        return Vec::new();
    };
    let others: Vec<(String, String)> = plan
        .items
        .iter()
        .filter(|other| other.id != item.id)
        .map(|other| (other.id.clone(), other.title.clone()))
        .collect();
    item.parent
        .iter()
        .map(|id| parent_text(id, &others, requirements, rules, journal))
        .collect()
}

/// The id and text of every code rule of the project; empty when the rules cannot be read.
pub fn rule_texts(repo: &Path, file: &LocalProject) -> Vec<(String, String)> {
    let Ok(loaded) = crate::wire_rules::load_rules(repo, file) else {
        return Vec::new();
    };
    let rules = loaded.rules.rules().iter();
    rules.map(|rule| (rule.id.clone(), rule.text.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_come_in_the_item_order_and_the_unknown_one_gets_a_fixed_text() -> Result<(), String> {
        let plan = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["R-002", "no-such-id", "R-001"], wave = 1 }]
unit = [{ id = "U-1", item = "P-001", title = "One", files = [], size = 10, what = "do one" }]
"#;
        let plan = kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?;
        let requirements = "### R-001 First\n- What: one\n### R-002 Second\n- What: two\n";
        let found = parent_texts(&plan, requirements, &[], &[], "U-1");
        let unknown = "No text is known for this parent now (no-such-id); judge the unit against the other parents.";
        let expected = [
            ("R-002", "### R-002 Second\n- What: two\n"),
            ("no-such-id", unknown),
            ("R-001", "### R-001 First\n- What: one\n"),
        ]
        .map(|(id, text)| ParentText {
            id: id.into(),
            text: text.into(),
        });
        assert_eq!(found, expected);
        Ok(())
    }

    #[test]
    fn a_removed_requirement_parent_keeps_its_place_with_a_fixed_text() -> Result<(), String> {
        let plan = r#"
wave = 1
item = [{ id = "P-026", title = "Item", parent = ["R-002", "R-005", "R-006"], wave = 1 }]
unit = [{ id = "U-1", item = "P-026", title = "One", files = [], size = 10, what = "w" }]
"#;
        let plan = kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?;
        let requirements = "### R-005 Five\n- What: five\n### R-006 Six\n- What: six\n";
        let found = parent_texts(&plan, requirements, &[], &[], "U-1");
        let ids: Vec<&str> = found.iter().map(|parent| parent.id.as_str()).collect();
        assert_eq!(ids, ["R-002", "R-005", "R-006"]);
        let first = found.first().map(|parent| parent.text.as_str());
        assert_eq!(first, Some(REMOVED_REQUIREMENT));
        assert!(found.get(1).is_some_and(|parent| parent.text.starts_with("### R-005 ")));
        // A later baseline that holds the id again gives its real text.
        let again = parent_texts(&plan, "### R-002 Two\n- What: two\n", &[], &[], "U-1");
        assert!(
            again
                .first()
                .is_some_and(|parent| parent.text.starts_with("### R-002 "))
        );
        Ok(())
    }

    #[test]
    fn parents_resolve_rule_ids_own_requirements_and_item_titles() -> Result<(), String> {
        let plan = r#"
wave = 1
item = [
  { id = "RULE-1", title = "Rule one", parent = ["module-header"], wave = 1 },
  { id = "old-rule-5841", title = "Old rule five", parent = ["kapel:R-114"], wave = 1 },
  { id = "child", title = "Child", parent = ["old-rule-5841"], wave = 1 },
]
unit = [
  { id = "U-1", item = "RULE-1", title = "One", files = [], size = 10, what = "w" },
  { id = "U-2", item = "old-rule-5841", title = "Two", files = [], size = 10, what = "w" },
  { id = "U-3", item = "child", title = "Three", files = [], size = 10, what = "w" },
]
"#;
        let plan = kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?;
        let rules = [(
            "module-header".to_string(),
            "Start each file with a header.".to_string(),
        )];
        let text_of = |unit: &str, rules: &[(String, String)]| {
            parent_texts(&plan, "", rules, &[], unit)
                .into_iter()
                .map(|p| p.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(text_of("U-1", &rules), ["Start each file with a header."]);
        assert_eq!(text_of("U-1", &[]).len(), 1);
        let own = text_of("U-2", &[]);
        assert!(own.first().is_some_and(|text| text.starts_with("### R-114 ")));
        assert_eq!(text_of("U-3", &[]), ["Old rule five"]);
        Ok(())
    }

    #[test]
    fn a_view_parent_resolves_from_the_journal_pairs() -> Result<(), String> {
        let plan = r#"
wave = 1
item = [{ id = "P-001", title = "Item", parent = ["view:view-1"], wave = 1 }]
unit = [{ id = "U-1", item = "P-001", title = "One", files = [], size = 10, what = "w" }]
"#;
        let plan = kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?;
        let journal = [("view:view-1".to_string(), "The owner's words: faster".to_string())];
        let version = ParentText {
            id: "view:view-1".into(),
            text: "No text is known for this parent now (view:view-1); judge the unit against the other parents."
                .into(),
        };
        assert_eq!(parent_texts(&plan, "", &[], &[], "U-1"), [version]);
        let found = parent_texts(&plan, "", &[], &journal, "U-1");
        let expected = ParentText {
            id: "view:view-1".into(),
            text: "The owner's words: faster".into(),
        };
        assert_eq!(found, [expected]);
        Ok(())
    }

    #[test]
    fn every_parent_of_the_live_plan_shapes_has_a_text() -> Result<(), String> {
        let plan = r#"
wave = 1
item = [
  { id = "P-026", title = "Cut", parent = ["R-002", "R-005", "R-006"], wave = 1 },
  { id = "RULE-1", title = "Rule", parent = ["module-header"], wave = 1 },
  { id = "old-rule-1", title = "Old", parent = ["kapel:R-114"], wave = 1 },
  { id = "child", title = "Child", parent = ["old-rule-1"], wave = 1 },
  { id = "views", title = "Views", parent = ["view:view-1", "version:2"], wave = 1 },
]
unit = [
  { id = "U-1", item = "P-026", title = "a", files = [], size = 10, what = "w" },
  { id = "U-2", item = "RULE-1", title = "b", files = [], size = 10, what = "w" },
  { id = "U-3", item = "old-rule-1", title = "c", files = [], size = 10, what = "w" },
  { id = "U-4", item = "child", title = "d", files = [], size = 10, what = "w" },
  { id = "U-5", item = "views", title = "e", files = [], size = 10, what = "w" },
]
"#;
        let plan = kapel_plan::parse_plan(plan).map_err(|error| format!("{error:?}"))?;
        let requirements = "### R-005 Five\n- What: five\n### R-006 Six\n- What: six\n";
        let rules = [(
            "module-header".to_string(),
            "Start each file with a header.".to_string(),
        )];
        let journal = [("view:view-1".to_string(), "The owner's words: faster".to_string())];
        for entry in &plan.units {
            let item = plan.items.iter().find(|item| item.id == entry.item).ok_or("no item")?;
            let found = parent_texts(&plan, requirements, &rules, &journal, &entry.id);
            let ids: Vec<&str> = found.iter().map(|parent| parent.id.as_str()).collect();
            assert_eq!(ids, item.parent, "{}", entry.id);
            assert!(found.iter().all(|parent| !parent.text.is_empty()), "{}", entry.id);
        }
        Ok(())
    }

    #[cfg(unix)]
    mod with_git {
        use super::*;
        use std::error::Error;

        type Outcome = Result<(), Box<dyn Error>>;

        /// A temp folder that is removed when dropped, also when an assert fails.
        struct Dir(PathBuf);

        impl Drop for Dir {
            fn drop(&mut self) {
                drop(std::fs::remove_dir_all(&self.0));
            }
        }

        fn git(repo: &Path, args: &[&str]) -> Outcome {
            let mut git = Command::new("git");
            git.args(["-c", "user.name=t", "-c", "user.email=t@localhost"]);
            let status = git.arg("-C").arg(repo).args(args).status()?;
            assert!(status.success(), "git {args:?}");
            Ok(())
        }

        fn commit(repo: &Path) -> Outcome {
            git(repo, &["commit", "-q", "--allow-empty", "--no-gpg-sign", "-m", "c"])
        }

        /// A temp folder with a repository `repo` that has one commit on main.
        fn setup(name: &str) -> Result<(Dir, PathBuf), Box<dyn Error>> {
            let dir = Dir(std::env::temp_dir().join(format!("kapel-unitdirs-{}-{name}", std::process::id())));
            let repo = dir.0.join("repo");
            std::fs::create_dir_all(&repo)?;
            git(&repo, &["init", "-q", "-b", "main"])?;
            commit(&repo)?;
            Ok((dir, repo))
        }

        #[test]
        fn new_folder_is_on_the_unit_branch_and_a_rework_keeps_its_base() -> Outcome {
            let (dir, repo) = setup("rework")?;
            let units = dir.0.join("units");
            let first = main_tip(&repo, "main").ok_or("no tip")?;
            let folder = ensure_unit_folder(&repo, &units, "U-1", "main")?;
            assert_eq!(folder, units.join("U-1"));
            assert_eq!(base_of(&units, "U-1"), Some(first.clone()));
            let head = std::fs::read_to_string(folder.join(".git/HEAD"))?;
            assert_eq!(head, "ref: refs/heads/unit/U-1\n");
            assert_eq!(main_tip(&folder, "unit/U-1"), Some(first.clone()));
            std::fs::write(folder.join("keep.txt"), "mine\n")?;
            commit(&repo)?;
            assert_ne!(main_tip(&repo, "main"), Some(first.clone()));
            assert_eq!(ensure_unit_folder(&repo, &units, "U-1", "main")?, folder);
            assert_eq!(base_of(&units, "U-1"), Some(first));
            assert!(folder.join("keep.txt").exists());
            Ok(())
        }

        #[test]
        fn a_half_made_folder_is_removed_and_the_next_call_makes_it() -> Outcome {
            let (dir, repo) = setup("half-made")?;
            let units = dir.0.join("units");
            let blocker = units.join("U-1.base");
            std::fs::create_dir_all(&blocker)?;
            assert!(ensure_unit_folder(&repo, &units, "U-1", "main").is_err());
            assert!(!units.join("U-1").exists());
            std::fs::remove_dir(&blocker)?;
            let folder = ensure_unit_folder(&repo, &units, "U-1", "main")?;
            assert_eq!(base_of(&units, "U-1"), main_tip(&repo, "main"));
            let mut config = Command::new("git");
            config.arg("-C").arg(&folder).args(["config", "--local", "user.name"]);
            assert_eq!(config.output()?.stdout, b"Kapel executor\n");
            Ok(())
        }

        #[test]
        fn existing_folder_without_a_base_file_is_an_error() -> Outcome {
            let (dir, repo) = setup("no-base")?;
            let units = dir.0.join("units");
            std::fs::create_dir_all(units.join("U-1"))?;
            assert!(ensure_unit_folder(&repo, &units, "U-1", "main").is_err());
            assert!(units.join("U-1").exists());
            assert_eq!(base_of(&units, "U-1"), None);
            Ok(())
        }
    }
}
