//! What the journal says about a handed-in commit under review (R-057, R-058).

use kapel_journal::{Event, Recorded};
use kapel_model::Role;

/// Whether the journal accepted the hand-in of `commit` (false: not there yet); an error ends the review.
pub(crate) fn accepted_hand_in(events: &[Recorded], project: &str, unit: &str, commit: &str) -> Result<bool, String> {
    let field = |event: &'_ Event, name: &str| Some(event.data.as_ref()?.get(name)?.as_str()?.to_owned());
    let started = events.iter().map(Recorded::event).rfind(|e| {
        let executor = field(e, "role").as_deref() == Some("executor");
        e.project == project && e.kind == "session_created" && e.unit.as_deref() == Some(unit) && executor
    });
    let from = started.map_or(0, |e| e.seq);
    let ours: Vec<&Event> = events
        .iter()
        .map(Recorded::event)
        .filter(|e| e.seq >= from && e.project == project && field(e, "unit").as_deref() == Some(unit))
        .collect();
    let accepted = ours
        .iter()
        .rfind(|e| e.kind == "result_handed_in" && field(e, "commit").as_deref() == Some(commit));
    let Some(accepted) = accepted else {
        let last = ours
            .iter()
            .rfind(|e| e.kind == "result_handed_in" || e.kind == "result_refused");
        return match last {
            Some(e) if e.kind == "result_refused" => Err("the hand-in was refused".to_owned()),
            _ => Ok(false),
        };
    };
    let rejected = |e: &&Event| e.kind == "session_start_rejected" && e.who.role == Role::Reviewer;
    if ours.iter().any(|e| e.seq > accepted.seq && rejected(e)) {
        return Err("the reviewer start was rejected".to_owned());
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use serde_json::{Value, json};
    use std::error::Error;
    use std::path::PathBuf;

    type R = Result<(), Box<dyn Error>>;

    /// A core on a journal in a temp folder, which is removed on drop.
    struct Temp(PathBuf, Core);

    impl Temp {
        fn new(label: &str) -> Result<Self, Box<dyn Error>> {
            let dir = std::env::temp_dir().join(format!("kapel-reviewjournal-{}-{label}", std::process::id()));
            std::fs::create_dir_all(&dir)?;
            let core = Core::open(&dir.join("j.jsonl"))?;
            Ok(Self(dir, core))
        }

        fn write(&mut self, kind: &str, role: &str, data: Value) -> R {
            let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": role}, "data": data});
            self.1.record(serde_json::from_value(event)?)?;
            Ok(())
        }

        fn hand_in(&mut self) -> R {
            let data = json!({"unit": "U-1", "commit": "c1", "session": "1"});
            self.write("result_handed_in", "executor", data)
        }

        fn answer(&self) -> Result<bool, String> {
            accepted_hand_in(self.1.events_after(0), "p", "U-1", "c1")
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_hand_in_not_yet_journalled_is_not_accepted() -> R {
        let temp = Temp::new("missing")?;
        assert_eq!(temp.answer(), Ok(false));
        Ok(())
    }

    #[test]
    fn a_journalled_hand_in_is_accepted() -> R {
        let mut temp = Temp::new("accepted")?;
        temp.hand_in()?;
        assert_eq!(temp.answer(), Ok(true));
        Ok(())
    }

    #[test]
    fn a_refused_hand_in_ends_the_review() -> R {
        let mut temp = Temp::new("refused")?;
        temp.write("result_refused", "executor", json!({"unit": "U-1"}))?;
        assert_eq!(temp.answer(), Err("the hand-in was refused".to_owned()));
        Ok(())
    }

    #[test]
    fn a_rejected_reviewer_start_after_the_hand_in_ends_the_review() -> R {
        let mut temp = Temp::new("rejected")?;
        temp.hand_in()?;
        temp.write("session_start_rejected", "reviewer", json!({"unit": "U-1"}))?;
        assert_eq!(temp.answer(), Err("the reviewer start was rejected".to_owned()));
        Ok(())
    }

    #[test]
    fn only_the_hand_in_of_the_current_executor_session_counts() -> R {
        let mut temp = Temp::new("rounds")?;
        temp.hand_in()?;
        temp.write("session_start_rejected", "reviewer", json!({"unit": "U-1"}))?;
        let created = json!({"seq": 0, "kind": "session_created", "project": "p", "unit": "U-1",
            "who": {"role": "executor"}, "data": {"role": "executor"}});
        temp.1.record(serde_json::from_value(created)?)?;
        assert_eq!(temp.answer(), Ok(false));
        temp.hand_in()?;
        assert_eq!(temp.answer(), Ok(true));
        temp.write("session_start_rejected", "reviewer", json!({"unit": "U-1"}))?;
        assert_eq!(temp.answer(), Err("the reviewer start was rejected".to_owned()));
        Ok(())
    }
}
