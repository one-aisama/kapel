//! Tells the owner once about a gate step of a unit, or the Skeleton step, that ended red or with no result (R-017, R-058).

use kapel_core::core::Core;
use kapel_gate::steps::outcome_of;
use kapel_model::RunOutcome;
use kapel_wire::inbox::record_item;
use kapel_word::{InboxItem, InboxKind};

const LINES: usize = 8;
const CHARS: usize = 600;

/// Raises the notification of `step` of `subject`, unless the journal ever held one, answered or
/// withdrawn since or not. `tail` must already be free of secrets.
pub(crate) fn tell(core: &mut Core, project: &str, subject: &str, step: &str, exit: Option<i32>, tail: &str) {
    let id = format!("gate/{project}/{subject}/{step}");
    let raised = core
        .events_after(0)
        .iter()
        .map(|recorded| recorded.event())
        .any(|event| {
            event.kind == "inbox_item_added" && event.data.as_ref().is_some_and(|data| data["id"] == id.as_str())
        });
    if raised {
        return;
    }
    let ended = match outcome_of(exit) {
        RunOutcome::Red => "Gate red",
        _ => "Gate has no result",
    };
    let title = format!("{ended}: {subject}, step {step}\n{}", last(tail));
    let item = InboxItem::new(&id, project, InboxKind::CenterQuestion, &title, subject);
    if let Err(error) = item
        .map_err(|error| format!("{error:?}"))
        .and_then(|item| record_item(core, &item).map_err(|error| error.to_string()))
    {
        eprintln!("kapel: cannot tell the owner about the gate of {subject}: {error}");
    }
}

/// The last lines of `output`, within both limits.
fn last(output: &str) -> String {
    let lines: Vec<&str> = output.trim_end().lines().collect();
    let kept = lines[lines.len().saturating_sub(LINES)..].join("\n");
    let skip = kept.chars().count().saturating_sub(CHARS);
    kept.chars().skip(skip).collect()
}

#[cfg(test)]
mod tests {
    use kapel_gate::steps::{Gate, StepResult};
    use kapel_runs::local::Unstarted;
    use kapel_wire::inbox::waiting_from_events;

    use crate::findingsjournal::{FindingsJournal, tell_ends};
    use crate::testdir::TestDir;

    use super::*;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn gate(exit: Option<i32>) -> Gate {
        let name = "test".to_owned();
        Gate {
            steps: vec![StepResult { name, exit }],
        }
    }

    #[test]
    fn two_red_ends_of_one_step_give_one_notification_with_the_tail() -> R {
        let dir = TestDir::new("kapel-gatenotice", "red")?;
        let pairs = vec![("api_key".to_owned(), "s3cr3t-value".to_owned())];
        let mut core = Core::open_with_secrets(&dir.join("j.jsonl"), pairs)?;
        let journal = FindingsJournal::default();
        std::fs::create_dir(dir.join(".git"))?;
        let name = if cfg!(windows) {
            r".git\kapel-step-output-0"
        } else {
            ".git/kapel-step-output-0"
        };
        let output = "first\n2\n3\n4\n5\n6\n7\n8\nkey s3cr3t-value\nlast\n";
        std::fs::write(dir.join(name), output)?;
        for commit in ["abc", "def"] {
            tell_ends(&journal.sender(), ("U-1", commit), &dir, (&gate(Some(1)), &[]));
            journal.record(&mut core, "demo");
        }
        let waiting = waiting_from_events(core.events_after(0));
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].id, "gate/demo/U-1/test");
        let title = &waiting[0].title;
        assert!(title.starts_with("Gate red: U-1, step test\n3\n"), "{title}");
        assert!(title.contains("secret:api_key") && title.ends_with("\nlast"));
        assert!(!title.contains("s3cr3t-value"));
        Ok(())
    }

    #[test]
    fn a_no_result_end_says_so() -> R {
        let dir = TestDir::new("kapel-gatenotice", "no-result")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        let missed = Unstarted {
            step: "test".to_owned(),
            text: "x".repeat(700),
        };
        tell_ends(&journal.sender(), ("U-1", "abc"), &dir, (&gate(None), &[missed]));
        journal.record(&mut core, "demo");
        let waiting = waiting_from_events(core.events_after(0));
        let expected = format!("Gate has no result: U-1, step test\n{}", "x".repeat(CHARS));
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].title, expected);
        Ok(())
    }

    #[test]
    fn a_red_step_with_unreadable_output_is_still_told() -> R {
        let dir = TestDir::new("kapel-gatenotice", "unreadable")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let journal = FindingsJournal::default();
        // First no output file at all, then a folder in its place.
        let mut stopped = gate(Some(1));
        stopped.steps.extend(Gate::planned(["later"]).steps);
        tell_ends(&journal.sender(), ("U-1", "abc"), &dir, (&stopped, &[]));
        std::fs::create_dir_all(dir.join(".git").join("kapel-step-output-0"))?;
        tell_ends(&journal.sender(), ("U-2", "abc"), &dir, (&gate(Some(1)), &[]));
        journal.record(&mut core, "demo");
        let waiting = waiting_from_events(core.events_after(0));
        let mut titles: Vec<&str> = waiting.iter().map(|item| item.title.as_str()).collect();
        titles.sort_unstable();
        let told = |unit| format!("Gate red: {unit}, step test\nthe output of the step could not be read");
        assert_eq!(titles, [told("U-1"), told("U-2")]);
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        assert_eq!(events.filter(|event| event.kind == "gate_step_output").count(), 2);
        Ok(())
    }
}
