//! Carries out the owner's answer to the dirty-checkout notice: commit the files, or leave them (R-041).

use kapel_core::core::Core;
use kapel_journal::Recorded;
use serde_json::{Value, json};

use crate::dirtyaction::{Place, commit_files, discard_files};
use crate::feed::{FeedParts, program_event, write};
use crate::mergestack::{notice_id, raise};
use kapel_project::projectfolders::project_folders;
use kapel_wire::inbox::record_item;
use kapel_word::{InboxItem, InboxKind};
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::remoteclone::RemoteRepo;

/// The event that tells an answer of the notice was carried out; `answer` is its number among the
/// answers of the item and `result` is `committed`, `left` or `failed`.
pub(crate) const HANDLED: &str = "dirty_answer_handled";

/// The id of the second question that asks again before the files are discarded.
pub(crate) fn confirm_id(project: &str) -> String {
    format!("dirty-main-confirm-{project}")
}

/// Asks the owner once more, before anything is lost.
fn ask_confirm(core: &mut Core, name: &str) {
    let title = "Discard the uncommitted files of the main checkout for good?";
    if let Ok(mut item) = InboxItem::new(&confirm_id(name), name, InboxKind::CenterQuestion, title, name) {
        item.options = ["Yes, discard them for good - it cannot be undone", "No, keep them"]
            .map(String::from)
            .to_vec();
        if let Err(error) = record_item(core, &item) {
            eprintln!("kapel: cannot ask to confirm the discard: {error}");
        }
    }
}

/// Carries out the latest answer of the notice that was not handled yet: choice 0 commits the files
/// of the latest blocked merge, choice 1 asks to confirm a discard, which only its yes carries out; choice 2 leaves them; a failed
/// commit or discard raises the notice again.
pub(crate) fn carry_out(core: &mut Core, parts: &FeedParts, fleet: &BTreeMap<String, Arc<RemoteRepo>>) {
    let name = &parts.project.name;
    let id = notice_id(name);
    let events = core.events_after(0).iter().map(Recorded::event);
    let of_name = events.clone().filter(|e| e.project == *name);
    let answers = |id: &str| -> Vec<Option<u64>> {
        (events.clone())
            .filter(|e| e.kind == "inbox_item_answered")
            .filter_map(|e| e.data.as_ref().filter(|d| d["item_id"] == id))
            .map(|data| data["choice"].as_u64())
            .collect()
    };
    let (choices, confirms) = (answers(&id), answers(&confirm_id(name)));
    let (number, confirmed) = (choices.len(), confirms.len());
    let handled = |key: &str, n: usize| {
        of_name.clone().any(|e| {
            let data = e.data.as_ref();
            e.kind == HANDLED && data.is_some_and(|d| d[key] == n)
        })
    };
    let done = handled("answer", number);
    let blocked = of_name
        .clone()
        .filter(|e| e.kind == "merge_blocked")
        .rev()
        .find(|e| e.data.as_ref().is_some_and(|d| d["files"].is_array()));
    // The hold of the device folder has no unit; its files are in the folder of the primary device.
    let on_device = blocked.is_some_and(|e| e.unit.as_deref().is_none_or(str::is_empty));
    let folder = project_folders(name, core.events_after(0)).map(|folders| folders.primary);
    let device = on_device.then(|| folder.and_then(|f| Some((fleet.get(&f.device)?.clone(), f.folder))));
    let place = || match &device {
        None => Ok(Place::Local(&parts.repo)),
        Some(Some((remote, folder))) => Ok(Place::Device(remote, folder)),
        Some(None) => Err("the device folder cannot be reached".to_owned()),
    };
    let files: Vec<String> = blocked
        .and_then(|e| e.data.as_ref()?["files"].as_array())
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    // A clean checkout or a merge of main after the block ends the hold: its files are no longer the owner's.
    let last = of_name.clone().rev().find(|e| {
        matches!(
            e.kind.as_str(),
            "merge_blocked" | "checkout_clean" | "main_move_started"
        )
    });
    let stale = last.is_some_and(|e| e.kind != "merge_blocked");
    if let (Some(Some(0)), false) = (confirms.last(), handled("confirm", confirmed)) {
        let result = match if stale {
            Ok(())
        } else {
            place().and_then(|at| discard_files(&at, &files))
        } {
            Ok(()) if stale => "stale",
            Ok(()) => "discarded",
            Err(error) => {
                write(core, program_event(parts, "note", "", json!({"text": &error})));
                raise(
                    core,
                    name,
                    &format!("The files of the main checkout could not be discarded: {error}"),
                );
                "failed"
            }
        };
        let data = json!({"confirm": confirmed, "result": result});
        write(core, program_event(parts, HANDLED, "", data));
    } else if let (Some(Some(1)), false) = (confirms.last(), handled("confirm", confirmed)) {
        write(
            core,
            program_event(parts, HANDLED, "", json!({"confirm": confirmed, "result": "kept"})),
        );
    }
    let result = match choices.last() {
        Some(Some(1)) if !done => {
            ask_confirm(core, name);
            "asked"
        }
        Some(Some(0)) if !done => match place().and_then(|at| commit_files(&at, &files)) {
            Ok(_) => "committed",
            Err(error) => {
                write(core, program_event(parts, "note", "", json!({"text": &error})));
                raise(
                    core,
                    name,
                    &format!("The files of the main checkout could not be committed: {error}"),
                );
                "failed"
            }
        },
        Some(Some(2)) if !done => "left",
        _ => return,
    };
    let data = json!({"answer": number, "result": result});
    write(core, program_event(parts, HANDLED, "", data));
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::mergejob::tests::Temp;
    use crate::mergestack::{MergeStack, tell_at};
    use kapel_wire::inbox::waiting_from_events;
    use std::collections::HashSet;
    use std::error::Error;
    use std::sync::Arc;

    #[test]
    fn leave_does_nothing_and_commit_takes_exactly_the_files_of_the_block() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("answer-dirty", "unit.rs")?;
        let project = "name = \"demo\"\nplan = \"p\"\nrequirements = \"r\"\nmain_branch = \"main\"\n\
            units_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
            roles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let mut stack = MergeStack::default();
        let answer = |core: &mut Core, choice: u64| {
            let data = json!({"item_id": "dirty-main-demo", "choice": choice});
            write(core, program_event(&parts, "inbox_item_answered", "", data));
        };
        let late = crate::silent::now_ms() + 16 * 60_000;
        temp.git(&["config", "user.name", "test"])?;
        temp.git(&["config", "user.email", "test@example.invalid"])?;
        std::fs::write(parts.repo.join("shared"), "owner edit")?;
        std::fs::write(parts.repo.join("other.txt"), "untouched")?;
        let files = vec!["shared".to_owned()];
        write(
            &mut core,
            program_event(&parts, "merge_blocked", "U-1", json!({"files": &files})),
        );
        let head = temp.git(&["rev-parse", "HEAD"])?;
        // Leave: nothing is done, and the same hold does not raise the notice again.
        raise(&mut core, "demo", "t");
        answer(&mut core, 2);
        stack.step(&mut core, &parts, &mut HashSet::new());
        tell_at(&mut core, "demo", &files, late);
        assert_eq!(temp.git(&["rev-parse", "HEAD"])?, head);
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        // A new hold raises it again; commit takes the listed file only, once.
        write(&mut core, program_event(&parts, "checkout_clean", "", json!({})));
        write(
            &mut core,
            program_event(&parts, "merge_blocked", "U-1", json!({"files": &files})),
        );
        tell_at(&mut core, "demo", &files, late);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        answer(&mut core, 0);
        stack.step(&mut core, &parts, &mut HashSet::new());
        stack.step(&mut core, &parts, &mut HashSet::new());
        let committed = temp.git(&["show", "--name-only", "--format=", "HEAD"])?;
        assert_eq!(committed, "shared");
        assert_eq!(temp.git(&["rev-list", "--count", &format!("{head}..HEAD")])?, "1");
        assert!(waiting_from_events(core.events_after(0)).is_empty());
        assert_eq!(temp.git(&["status", "--porcelain"])?, "?? other.txt");
        Ok(())
    }

    #[test]
    fn discard_needs_the_second_yes_and_takes_exactly_the_files() -> Result<(), Box<dyn Error>> {
        let temp = Temp::forked("confirm-dirty", "unit.rs")?;
        let project = "name = \"demo\"\nplan = \"p\"\nrequirements = \"r\"\nmain_branch = \"main\"\n\
            units_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
            roles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let mut stack = MergeStack::default();
        let answer = |core: &mut Core, item: &str, choice: u64| {
            let data = json!({"item_id": item, "choice": choice});
            write(core, program_event(&parts, "inbox_item_answered", "", data));
        };
        let waiting = |core: &Core| waiting_from_events(core.events_after(0)).len();
        let files = vec!["shared".to_owned()];
        let hold = |core: &mut Core| {
            write(core, program_event(&parts, "checkout_clean", "", json!({})));
            write(
                core,
                program_event(&parts, "merge_blocked", "U-1", json!({"files": &files})),
            );
            raise(core, "demo", "t");
        };
        std::fs::write(parts.repo.join("other.txt"), "untouched")?;
        std::fs::write(parts.repo.join("shared"), "owner edit")?;
        // The discard answer alone only asks again; the yes restores the listed file only.
        hold(&mut core);
        answer(&mut core, "dirty-main-demo", 1);
        stack.step(&mut core, &parts, &mut HashSet::new());
        assert_eq!(std::fs::read_to_string(parts.repo.join("shared"))?, "owner edit");
        assert_eq!(waiting(&core), 1);
        tell_at(&mut core, "demo", &files, crate::silent::now_ms() + 16 * 60_000);
        assert_eq!(waiting(&core), 1);
        answer(&mut core, "dirty-main-confirm-demo", 0);
        stack.step(&mut core, &parts, &mut HashSet::new());
        assert_eq!(temp.git(&["status", "--porcelain"])?, "?? other.txt");
        // The no keeps the files and nothing is raised again for the same hold.
        std::fs::write(parts.repo.join("shared"), "owner edit")?;
        hold(&mut core);
        answer(&mut core, "dirty-main-demo", 1);
        stack.step(&mut core, &parts, &mut HashSet::new());
        answer(&mut core, "dirty-main-confirm-demo", 1);
        stack.step(&mut core, &parts, &mut HashSet::new());
        tell_at(&mut core, "demo", &files, crate::silent::now_ms() + 16 * 60_000);
        assert_eq!(std::fs::read_to_string(parts.repo.join("shared"))?, "owner edit");
        assert_eq!(waiting(&core), 0);
        // A clean checkout takes the confirm item back.
        hold(&mut core);
        answer(&mut core, "dirty-main-demo", 1);
        stack.step(&mut core, &parts, &mut HashSet::new());
        assert_eq!(waiting(&core), 1);
        crate::mergestack::withdraw_notice(&mut core, "demo");
        assert_eq!(waiting(&core), 0);
        // A stale yes after a clean checkout discards nothing.
        hold(&mut core);
        answer(&mut core, "dirty-main-demo", 1);
        stack.step(&mut core, &parts, &mut HashSet::new());
        write(&mut core, program_event(&parts, "checkout_clean", "", json!({})));
        answer(&mut core, "dirty-main-confirm-demo", 0);
        stack.step(&mut core, &parts, &mut HashSet::new());
        assert_eq!(std::fs::read_to_string(parts.repo.join("shared"))?, "owner edit");
        Ok(())
    }

    #[test]
    fn commit_in_the_device_folder_makes_one_commit_there_and_none_here() -> Result<(), Box<dyn Error>> {
        use crate::remoteclone::core_git;
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};
        use kapel_journal::Who;
        use kapel_model::Role;
        use kapel_project::card::ProjectKind;
        use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
        let temp = Temp::forked("answer-device", "unit.rs")?;
        let fixture = Fixture::new("answer-device", LOCAL_SH);
        let project = "name = \"demo\"\nplan = \"p\"\nrequirements = \"r\"\nmain_branch = \"main\"\n\
            units_folder = \"u\"\nrequired_systems = [\"linux\"]\nenv_version = \"1\"\n\
            roles.executor = { model = \"a\", effort = \"medium\" }\nroles.reviewer = { model = \"b\", effort = \"high\" }";
        let parts = FeedParts {
            repo: temp.0.join("repo"),
            units: temp.0.join("units"),
            project: kapel_project::localproject::parse_project(project)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: Arc::new(Host::new()?),
            limiter: toml::from_str("")?,
            assumed: None,
        };
        let mut core = Core::open(&temp.0.join("journal.jsonl"))?;
        let owner = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let kind = ProjectKind::New;
        let registered = crate::wire_register::register_event(core.events_after(0), "demo", kind, owner.clone())?;
        core.record(registered.ok_or("registered already")?.1)?;
        let primary = DeviceFolder {
            device: "dev-a".into(),
            folder: temp.0.join("dev").display().to_string(),
        };
        let folders = ProjectFolders {
            primary,
            others: Vec::new(),
        };
        core.record(folders_event("demo", owner, &folders).map_err(|e| format!("{e:?}"))?)?;
        let dev = temp.0.join("dev");
        core_git(&temp.0, &["clone", "-q", "repo", "dev"])?;
        core_git(&dev, &["config", "user.name", "test"])?;
        core_git(&dev, &["config", "user.email", "test@example.invalid"])?;
        std::fs::write(dev.join("shared"), "owner edit")?;
        let mut stack = MergeStack::default();
        stack.fleet.insert("dev-a".to_owned(), Arc::new(fixture.remote()));
        let before = String::from_utf8_lossy(&core_git(&dev, &["rev-parse", "HEAD"])?)
            .trim()
            .to_owned();
        std::fs::write(parts.repo.join("two.rs"), "two")?;
        temp.git(&["add", "two.rs"])?;
        temp.git(&["commit", "-q", "-m", "two"])?;
        let (late, head) = (crate::silent::now_ms() + 16 * 60_000, temp.git(&["rev-parse", "HEAD"])?);
        let files = vec!["shared".to_owned()];
        stack.step(&mut core, &parts, &mut HashSet::new());
        tell_at(&mut core, "demo", &files, late);
        assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
        let data = json!({"item_id": "dirty-main-demo", "choice": 0});
        write(&mut core, program_event(&parts, "inbox_item_answered", "", data));
        stack.device_at = None;
        stack.step(&mut core, &parts, &mut HashSet::new());
        tell_at(&mut core, "demo", &files, late);
        let count = core_git(&dev, &["rev-list", "--count", &format!("{before}..HEAD")])?;
        assert_eq!(String::from_utf8_lossy(&count).trim(), "1");
        assert_eq!(temp.git(&["rev-parse", "HEAD"])?, head);
        assert!(stack.device_dirty.is_none() && waiting_from_events(core.events_after(0)).is_empty());
        Ok(())
    }
}
