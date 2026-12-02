//! Reviewer start: the review task and the range under review are the starting prompt (R-005, R-057, R-058).

use crate::start::{Refused, StartError, Started, WorkerRequest, admit, refused};
use kapel_gate::reviewtask::{ParentText, answer_section, build_review_task};
use kapel_model::Role;
use kapel_plan::PlanFile;

/// The start of a reviewer of the range `base..commit` of a unit. It gets no write root, so every guarded write is refused.
pub fn start_reviewer(
    req: WorkerRequest,
    project: &str,
    unit_id: &str,
    plan: &PlanFile,
    parents: &[ParentText],
    base: &str,
    commit: &str,
) -> Result<Started, Box<Refused>> {
    let record = admit(req, Role::Reviewer, project, unit_id)?;
    match review_task(plan, unit_id, parents) {
        Ok(task) => Ok(Started {
            prompt: task + &answer_section(base, commit),
            write_roots: Vec::new(),
            record,
        }),
        Err(error) => Err(refused(&record, project, Some(unit_id), error)),
    }
}

/// The review task of a planned unit; `parents` must be its item's parent list, in the same order.
fn review_task(plan: &PlanFile, unit_id: &str, parents: &[ParentText]) -> Result<String, StartError> {
    let unknown = || StartError::UnknownUnit(unit_id.to_string());
    let unit = plan.units.iter().find(|u| u.id == unit_id).ok_or_else(unknown)?;
    let item = plan.items.iter().find(|i| i.id == unit.item).ok_or_else(unknown)?;
    if !parents.iter().map(|p| &p.id).eq(&item.parent) {
        return Err(StartError::ParentTexts);
    }
    build_review_task(&unit.title, &item.title, parents).map_err(|_| StartError::ParentTexts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::tests::request;
    use crate::workerinput::{InputError, WorkerInput};
    use kapel_plan::parse_plan;

    const PLAN: &str = r#"
wave = 1
item = [
  { id = "P-001", title = "Item", parent = ["R-1", "R-2"], wave = 1 },
  { id = "P-002", title = "Orphan", wave = 1 },
]
unit = [
  { id = "U-001", item = "P-001", title = "One", files = ["a.rs"], size = 10, what = "do one" },
  { id = "U-002", item = "P-002", title = "Two", files = ["b.rs"], size = 10, what = "do two" },
  { id = "U-003", item = "P-009", title = "Three", files = ["c.rs"], size = 10, what = "do three" },
]
"#;

    fn parents(ids: &[&str]) -> Vec<ParentText> {
        let parent = |id: &&str| ParentText {
            id: id.to_string(),
            text: format!("text of {id}"),
        };
        ids.iter().map(parent).collect()
    }

    fn reviewer() -> WorkerRequest {
        let mut req = request();
        req.session.role = Role::Reviewer;
        req
    }

    fn start(req: WorkerRequest, unit: &str, ids: &[&str]) -> Result<Started, Box<Refused>> {
        let plan = parse_plan(PLAN).expect("plan");
        start_reviewer(req, "p", unit, &plan, &parents(ids), "b0", "c1")
    }

    fn assert_refused(req: WorkerRequest, unit: &str, ids: &[&str], error: StartError) {
        let got = start(req, unit, ids).expect_err("refused");
        let event = got.event.expect("event");
        assert_eq!(
            (event.kind.as_str(), event.project.as_str()),
            ("session_start_rejected", "p")
        );
        assert_eq!(event.data["unit"], unit);
        assert_eq!(event.data["reason"], error.to_string());
        assert_eq!(got.error, error);
    }

    #[test]
    fn prompt_is_the_review_task_with_the_answer_section_and_there_is_no_write_root() {
        let got = start(reviewer(), "U-001", &["R-1", "R-2"]).expect("started");
        let task = build_review_task("One", "Item", &parents(&["R-1", "R-2"]));
        assert_eq!(Ok(got.prompt), task.map(|task| task + &answer_section("b0", "c1")));
        assert!(got.write_roots.is_empty());
    }

    #[test]
    fn missing_extra_and_reordered_parent_texts_are_refused() {
        for ids in [&["R-1"][..], &["R-1", "R-2", "R-3"], &["R-2", "R-1"]] {
            assert_refused(reviewer(), "U-001", ids, StartError::ParentTexts);
        }
    }

    #[test]
    fn item_without_parents_is_refused() {
        assert_refused(reviewer(), "U-002", &[], StartError::ParentTexts);
    }

    #[test]
    fn unknown_unit_and_unit_of_an_unknown_item_are_refused() {
        for unit in ["U-009", "U-003"] {
            assert_refused(reviewer(), unit, &[], StartError::UnknownUnit(unit.into()));
        }
    }

    #[test]
    fn executor_role_and_owner_conversation_are_refused() {
        let ids = ["R-1", "R-2"];
        assert_refused(request(), "U-001", &ids, StartError::WrongRole(Role::Executor));
        let mut req = reviewer();
        req.inputs.push(WorkerInput::OwnerConversation);
        let input = InputError::Foreign(vec![WorkerInput::OwnerConversation]);
        assert_refused(req, "U-001", &ids, StartError::Input(input));
    }
}
