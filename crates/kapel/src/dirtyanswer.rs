//! Carries out the owner's answer to the dirty-checkout notice: commit the files, or leave them (R-041).

use kapel_core::core::Core;
use kapel_journal::Recorded;
use serde_json::{Value, json};

use crate::dirtyaction::commit_files;
use crate::feed::{FeedParts, program_event, write};
use crate::mergestack::{notice_id, raise};

/// The event that tells an answer of the notice was carried out; `answer` is its number among the
/// answers of the item and `result` is `committed`, `left` or `failed`.
pub(crate) const HANDLED: &str = "dirty_answer_handled";

/// Carries out the latest answer of the notice that was not handled yet: choice 0 commits the files
/// of the latest blocked merge, choice 2 leaves them; a failed commit raises the notice again.
pub(crate) fn carry_out(core: &mut Core, parts: &FeedParts) {
    let name = &parts.project.name;
    let id = notice_id(name);
    let events = core.events_after(0).iter().map(Recorded::event);
    let of_name = events.clone().filter(|e| e.project == *name);
    let choices: Vec<_> = (events.clone())
        .filter(|e| e.kind == "inbox_item_answered")
        .filter_map(|e| e.data.as_ref().filter(|d| d["item_id"] == id.as_str()))
        .map(|data| data["choice"].as_u64())
        .collect();
    let number = choices.len();
    let done = of_name.clone().any(|e| {
        let data = e.data.as_ref();
        e.kind == HANDLED && data.is_some_and(|d| d["answer"] == number)
    });
    let blocked = of_name
        .filter(|e| e.kind == "merge_blocked")
        .rev()
        .find_map(|e| e.data.as_ref()?["files"].as_array());
    let files: Vec<String> = blocked
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let result = match choices.last() {
        Some(Some(0)) if !done => match commit_files(&parts.repo, &files) {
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
}
