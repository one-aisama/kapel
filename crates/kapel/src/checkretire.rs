//! A check whose file a merged unit removed is retired from the full run; the removals are journaled (R-078, R-079).

use std::collections::BTreeMap;
use std::path::Path;

use kapel_core::core::Core;
use kapel_journal::{Event, Recorded, State, Who};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{PlanFile, check_files_deleted_later, named_files};

use crate::remoteclone::core_git;

/// The check of `unit` is retired because the unit `by` removed `file`, which the check names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retired {
    pub unit: String,
    pub by: String,
    pub file: String,
}

enum FileState<'a> {
    RemovedBy(&'a str),
    Added,
}

fn program_event(project: &str, kind: &str, unit: &str, commit: Option<&str>, data: serde_json::Value) -> Event {
    Event {
        seq: 0,
        kind: kind.to_owned(),
        project: project.to_owned(),
        who: Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        },
        unit: Some(unit.to_owned()),
        attempt: None,
        run: None,
        device: None,
        commit: commit.map(str::to_owned),
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(data),
    }
}

fn changed_files(repo: &Path, merge: &str, filter: &str) -> Result<Vec<String>, String> {
    let first_parent = format!("{merge}^1");
    let filter = format!("--diff-filter={filter}");
    let out = core_git(repo, &["diff", "--name-only", &filter, &first_parent, merge])?;
    Ok(String::from_utf8_lossy(&out).lines().map(str::to_owned).collect())
}

/// Journals `merge_removed` with the files the merge commit deleted and added against its first parent;
/// a failed read is only printed, and nothing is journaled when both lists are empty.
pub fn record_removals(core: &mut Core, project: &str, unit: &str, repo: &Path, merge: &str) {
    let read = changed_files(repo, merge, "D").and_then(|removed| Ok((removed, changed_files(repo, merge, "A")?)));
    let (removed, added) = match read {
        Ok(lists) => lists,
        Err(error) => {
            eprintln!("kapel: the files of the merge {merge} are not read: {error}");
            return;
        }
    };
    if removed.is_empty() && added.is_empty() {
        return;
    }
    let data = serde_json::json!({"removed": removed, "added": added});
    if let Err(error) = core.record(program_event(project, "merge_removed", unit, Some(merge), data)) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

fn names<'a>(data: &'a serde_json::Value, key: &str) -> impl Iterator<Item = &'a str> {
    data.get(key)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
}

/// The units whose check names a file that another unit in `merged` or done removed and no merge added again.
pub fn retired_checks(plan: &PlanFile, merged: &[String], events: &[Recorded], project: &str) -> Vec<Retired> {
    let mut files: BTreeMap<&str, FileState> = BTreeMap::new();
    for event in events.iter().map(Recorded::event) {
        let (Some(by), Some(data)) = (event.unit.as_deref(), event.data.as_ref()) else {
            continue;
        };
        if event.kind != "merge_removed" || event.project != project {
            continue;
        }
        files.extend(names(data, "removed").map(|file| (file, FileState::RemovedBy(by))));
        files.extend(names(data, "added").map(|file| (file, FileState::Added)));
    }
    let state = State::from_events(events);
    let stands = |id: &str| merged.iter().any(|m| m == id) || state.status_in(project, id) == Some(UnitStatus::Done);
    let mut retired = Vec::new();
    for unit in &plan.units {
        let gone = named_files(&unit.check)
            .into_iter()
            .find_map(|file| match files.get(file.as_str()) {
                Some(FileState::RemovedBy(by)) if *by != unit.id && stands(by) => Some((by.to_string(), file)),
                _ => None,
            });
        if let Some((by, file)) = gone {
            retired.push(Retired {
                unit: unit.id.clone(),
                by,
                file,
            });
        }
    }
    retired
}

/// Journals `check_retired` for each retired check not journaled yet; the event is the unit that removed the file.
pub fn journal_retired(core: &mut Core, project: &str, plan: &PlanFile, merged: &[String]) {
    let retired = retired_checks(plan, merged, core.events_after(0), project);
    let known = |events: &[Recorded], one: &Retired| {
        events.iter().map(Recorded::event).any(|event| {
            let data = event.data.as_ref();
            let field = |key| data.and_then(|data| data.get(key)?.as_str());
            event.kind == "check_retired"
                && event.project == project
                && field("unit") == Some(one.unit.as_str())
                && field("by") == Some(one.by.as_str())
                && field("file") == Some(one.file.as_str())
        })
    };
    for one in retired {
        if known(core.events_after(0), &one) {
            continue;
        }
        let data = serde_json::json!({"unit": one.unit, "by": one.by, "file": one.file});
        if let Err(error) = core.record(program_event(project, "check_retired", &one.by, None, data)) {
            eprintln!("kapel: an event is not recorded: {error}");
        }
    }
}

/// The plan's checks that name a file a later unit deletes, as the `{unit, later, file}` objects of the plan event.
pub fn deleted_later_json(plan: &PlanFile) -> serde_json::Value {
    let found = check_files_deleted_later(plan);
    found
        .iter()
        .map(|one| serde_json::json!({"unit": one.unit, "later": one.later, "file": one.file}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_plan::parse_plan;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn unit(id: &str, check: &str) -> String {
        format!(
            "[[unit]]\nid = \"{id}\"\nitem = \"P-1\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\ncheck = \"{check}\"\n"
        )
    }

    fn plan() -> Result<PlanFile, String> {
        let text = format!(
            "wave = 1\n{}{}",
            unit("U-1", "pytest -q tests/a.py"),
            unit("U-2", "cargo test")
        );
        parse_plan(&text).map_err(|e| format!("{e:?}"))
    }

    fn merged(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn journal(dir: &Path, removals: &[(&str, &str, &[&str], &[&str])]) -> Result<Core, Box<dyn std::error::Error>> {
        let mut core = open_core(dir)?;
        for (project, unit, removed, added) in removals {
            let data = serde_json::json!({"removed": removed, "added": added});
            core.record(program_event(project, "merge_removed", unit, Some("c1"), data))?;
        }
        Ok(core)
    }

    fn retired_by(core: &Core, ids: &[&str]) -> Result<Vec<Retired>, String> {
        Ok(retired_checks(&plan()?, &merged(ids), core.events_after(0), "demo"))
    }

    #[test]
    fn a_check_is_retired_when_another_merged_unit_removed_its_file() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "retired")?;
        let core = journal(&dir, &[("demo", "U-2", &["tests/a.py"], &[])])?;
        let want = Retired {
            unit: "U-1".into(),
            by: "U-2".into(),
            file: "tests/a.py".into(),
        };
        assert_eq!(retired_by(&core, &["U-1", "U-2"])?, [want]);
        Ok(())
    }

    #[test]
    fn a_file_added_again_later_keeps_the_check() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "added")?;
        let removals: [(&str, &str, &[&str], &[&str]); 2] = [
            ("demo", "U-2", &["tests/a.py"], &[]),
            ("demo", "U-3", &[], &["tests/a.py"]),
        ];
        let core = journal(&dir, &removals)?;
        assert!(retired_by(&core, &["U-1", "U-2", "U-3"])?.is_empty());
        Ok(())
    }

    #[test]
    fn a_unit_never_retires_its_own_check() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "own")?;
        let core = journal(&dir, &[("demo", "U-1", &["tests/a.py"], &[])])?;
        assert!(retired_by(&core, &["U-1"])?.is_empty());
        Ok(())
    }

    #[test]
    fn a_remover_that_is_not_merged_retires_nothing() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "unmerged")?;
        let core = journal(&dir, &[("demo", "U-2", &["tests/a.py"], &[])])?;
        assert!(retired_by(&core, &["U-1"])?.is_empty());
        Ok(())
    }

    #[test]
    fn the_removals_of_another_project_count_for_nothing() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "other")?;
        let core = journal(&dir, &[("other", "U-2", &["tests/a.py"], &[])])?;
        assert!(retired_by(&core, &["U-1", "U-2"])?.is_empty());
        Ok(())
    }

    fn open_core(dir: &Path) -> Result<Core, Box<dyn std::error::Error>> {
        Ok(Core::open(&dir.join("journal.jsonl"))?)
    }

    fn count(core: &Core, kind: &str) -> usize {
        core.events_after(0)
            .iter()
            .filter(|recorded| recorded.event().kind == kind)
            .count()
    }

    #[test]
    fn a_retirement_is_journaled_once() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "journal")?;
        let mut core = journal(&dir, &[("demo", "U-2", &["tests/a.py"], &[])])?;
        let ids = merged(&["U-1", "U-2"]);
        journal_retired(&mut core, "demo", &plan()?, &ids);
        journal_retired(&mut core, "demo", &plan()?, &ids);
        assert_eq!(count(&core, "check_retired"), 1);
        let events = core.events_after(0);
        let event = events.iter().map(Recorded::event).find(|e| e.kind == "check_retired");
        assert_eq!(event.and_then(|e| e.unit.as_deref()), Some("U-2"));
        assert_eq!(
            event.and_then(|e| e.data.clone()),
            Some(serde_json::json!({"unit": "U-1", "by": "U-2", "file": "tests/a.py"}))
        );
        Ok(())
    }

    fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
        let identity = [
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        let all: Vec<&str> = identity.iter().chain(args).copied().collect();
        core_git(repo, &all).map(|out| String::from_utf8_lossy(&out).trim().to_owned())
    }

    #[test]
    fn a_merge_that_deletes_a_file_journals_merge_removed() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "repo")?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join("tests"))?;
        git(&repo, &["init", "-q", "-b", "main"])?;
        std::fs::write(repo.join("tests/a.py"), "x")?;
        git(&repo, &["add", "-A"])?;
        git(&repo, &["commit", "-q", "-m", "base"])?;
        git(&repo, &["checkout", "-q", "-b", "unit"])?;
        git(&repo, &["rm", "-q", "tests/a.py"])?;
        std::fs::write(repo.join("b.txt"), "y")?;
        git(&repo, &["add", "-A"])?;
        git(&repo, &["commit", "-q", "-m", "change"])?;
        git(&repo, &["checkout", "-q", "main"])?;
        git(&repo, &["merge", "-q", "--no-ff", "-m", "merge", "unit"])?;
        let merge = git(&repo, &["rev-parse", "HEAD"])?;
        let mut core = open_core(&dir)?;
        record_removals(&mut core, "demo", "U-2", &repo, &merge);
        let events = core.events_after(0);
        let event = events.iter().map(Recorded::event).find(|e| e.kind == "merge_removed");
        let data = serde_json::json!({"removed": ["tests/a.py"], "added": ["b.txt"]});
        assert_eq!(event.and_then(|e| e.data.clone()), Some(data));
        assert_eq!(event.and_then(|e| e.commit.clone()), Some(merge));
        Ok(())
    }

    #[test]
    fn a_merge_that_changes_no_file_name_journals_nothing() -> Outcome {
        let dir = TestDir::new("kapel-checkretire", "quiet")?;
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo)?;
        git(&repo, &["init", "-q", "-b", "main"])?;
        std::fs::write(repo.join("a.txt"), "x")?;
        git(&repo, &["add", "-A"])?;
        git(&repo, &["commit", "-q", "-m", "base"])?;
        git(&repo, &["checkout", "-q", "-b", "unit"])?;
        std::fs::write(repo.join("a.txt"), "z")?;
        git(&repo, &["commit", "-q", "-am", "edit"])?;
        git(&repo, &["checkout", "-q", "main"])?;
        git(&repo, &["merge", "-q", "--no-ff", "-m", "merge", "unit"])?;
        let merge = git(&repo, &["rev-parse", "HEAD"])?;
        let mut core = open_core(&dir)?;
        record_removals(&mut core, "demo", "U-2", &repo, &merge);
        assert_eq!(count(&core, "merge_removed"), 0);
        Ok(())
    }
}
