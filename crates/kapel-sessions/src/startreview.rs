//! Reviewer start: the review task and the range under review are the starting prompt (R-005, R-057, R-058).

use crate::start::{Refused, StartError, Started, WorkerRequest, admit, refused};
use kapel_gate::reviewtask::{AddedQuestion, ParentText, answer_section, build_review_task_with};
use kapel_model::Role;
use kapel_plan::PlanFile;

/// What the project's system adds to the reviewer's task: questions and security rules (R-147).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Additions {
    pub questions: Vec<AddedQuestion>,
    pub security_rules: Vec<(String, String)>,
}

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
    start_reviewer_with(
        req,
        project,
        unit_id,
        plan,
        parents,
        (base, commit),
        &Additions::default(),
    )
}

/// `start_reviewer` whose task also holds the added questions and security rules (R-147).
pub fn start_reviewer_with(
    req: WorkerRequest,
    project: &str,
    unit_id: &str,
    plan: &PlanFile,
    parents: &[ParentText],
    (base, commit): (&str, &str),
    added: &Additions,
) -> Result<Started, Box<Refused>> {
    let record = admit(req, Role::Reviewer, project, unit_id)?;
    match review_task(plan, unit_id, parents, added) {
        Ok(task) => Ok(Started {
            prompt: task + &answer_section(base, commit),
            write_roots: Vec::new(),
            record,
        }),
        Err(error) => Err(refused(&record, project, Some(unit_id), error)),
    }
}

/// One unit of a batch review: its id, parent texts and the commit range under review.
#[derive(Debug, Clone, Copy)]
pub struct BatchReview<'a> {
    pub unit_id: &'a str,
    pub parents: &'a [ParentText],
    pub base: &'a str,
    pub commit: &'a str,
}

/// How a reviewer of a batch answers; `parse_batch_verdicts` reads it.
const BATCH_ANSWER: &str = "Answer for every unit above, each on its own. For each unit write a line `UNIT <id>`, \
then on the next line exactly `VERDICT: pass` or `VERDICT: fail`, then the reasons.\n\
Write each non-blocking finding on a line of its own among the reasons of its unit, exactly as \
`FINDING: <file> | <estimated added lines> | <what> | <way of checking or ->`.\n";

/// The start of one reviewer for a batch of units, admitted as `start_reviewer` is; no write root.
pub fn start_batch_reviewer(
    req: WorkerRequest,
    project: &str,
    plan: &PlanFile,
    units: &[BatchReview<'_>],
    added: &Additions,
) -> Result<Started, Box<Refused>> {
    let first = units.first().map_or("", |u| u.unit_id);
    let record = admit(req, Role::Reviewer, project, first)?;
    if units.is_empty() {
        return Err(refused(&record, project, None, StartError::EmptyBatch));
    }
    let mut prompt = String::new();
    for u in units {
        match review_task(plan, u.unit_id, u.parents, added) {
            Ok(task) => prompt.push_str(&format!(
                "## UNIT {}\n{task}The change under review is the commit range `{}..{}`.\n\n",
                u.unit_id, u.base, u.commit
            )),
            Err(error) => return Err(refused(&record, project, Some(u.unit_id), error)),
        }
    }
    prompt.push_str(BATCH_ANSWER);
    Ok(Started {
        prompt,
        write_roots: Vec::new(),
        record,
    })
}

/// The review task of a planned unit; `parents` must be its item's parent list, in the same order.
fn review_task(
    plan: &PlanFile,
    unit_id: &str,
    parents: &[ParentText],
    added: &Additions,
) -> Result<String, StartError> {
    let unknown = || StartError::UnknownUnit(unit_id.to_string());
    let unit = plan.units.iter().find(|u| u.id == unit_id).ok_or_else(unknown)?;
    let item = plan.items.iter().find(|i| i.id == unit.item).ok_or_else(unknown)?;
    if !parents.iter().map(|p| &p.id).eq(&item.parent) {
        return Err(StartError::ParentTexts {
            item: item.id.clone(),
            expected: item.parent.clone(),
            got: parents.iter().map(|p| p.id.clone()).collect(),
        });
    }
    build_review_task_with(
        &unit.title,
        &item.title,
        parents,
        &added.questions,
        &added.security_rules,
    )
    .map_err(|_| StartError::NoParents(item.id.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::tests::request;
    use crate::workerinput::{InputError, WorkerInput};
    use kapel_gate::reviewtask::build_review_task;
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

    fn batch(req: WorkerRequest, units: &[(&str, &str)]) -> Result<Started, Box<Refused>> {
        let plan = parse_plan(PLAN).expect("plan");
        let texts = parents(&["R-1", "R-2"]);
        let units: Vec<_> = units
            .iter()
            .map(|&(unit_id, commit)| BatchReview {
                unit_id,
                parents: &texts,
                base: "b0",
                commit,
            })
            .collect();
        start_batch_reviewer(req, "p", &plan, &units, &Additions::default())
    }

    #[test]
    fn the_task_of_a_started_reviewer_holds_the_question_only_when_it_is_added() {
        let plan = parse_plan(PLAN).expect("plan");
        let question = AddedQuestion {
            id: "question-tests".into(),
            text: "Do the tests cover the boundaries?".into(),
        };
        let on = Additions {
            questions: vec![question],
            security_rules: Vec::new(),
        };
        let ps = parents(&["R-1", "R-2"]);
        let range = ("b0", "c1");
        let with = start_reviewer_with(reviewer(), "p", "U-001", &plan, &ps, range, &on).expect("on");
        assert!(
            with.prompt
                .contains("question-tests: Do the tests cover the boundaries?")
        );
        let off = Additions::default();
        let without = start_reviewer_with(reviewer(), "p", "U-001", &plan, &ps, range, &off).expect("off");
        assert!(!without.prompt.contains("Do the tests cover the boundaries?"));
    }

    #[test]
    fn batch_prompt_holds_each_task_and_range_and_there_is_no_write_root() {
        let got = batch(reviewer(), &[("U-001", "c1"), ("U-001", "c2")]).expect("started");
        let task = build_review_task("One", "Item", &parents(&["R-1", "R-2"])).expect("task");
        for commit in ["c1", "c2"] {
            let part = format!("## UNIT U-001\n{task}The change under review is the commit range `b0..{commit}`.\n");
            assert!(got.prompt.contains(&part), "{}", got.prompt);
        }
        assert!(got.prompt.ends_with(BATCH_ANSWER));
        assert!(got.write_roots.is_empty());
    }

    #[test]
    fn batch_is_refused_as_a_single_start_is() {
        let wrong = batch(request(), &[("U-001", "c1")]).expect_err("role");
        assert_eq!(wrong.error, StartError::WrongRole(Role::Executor));
        let unknown = batch(reviewer(), &[("U-001", "c1"), ("U-009", "c2")]).expect_err("unit");
        assert_eq!(unknown.error, StartError::UnknownUnit("U-009".into()));
        assert_eq!(unknown.event.expect("event").data["unit"], "U-009");
    }

    #[test]
    fn empty_batch_is_refused_with_its_own_error_and_no_unit() {
        let empty = batch(reviewer(), &[]).expect_err("empty");
        assert_eq!(empty.error, StartError::EmptyBatch);
        let event = empty.event.expect("event");
        assert_eq!(event.data["reason"], StartError::EmptyBatch.to_string());
        assert!(event.data.get("unit").is_none());
    }

    #[test]
    fn missing_extra_and_reordered_parent_texts_are_refused() {
        for (ids, got) in [
            (&["R-1"][..], "R-1"),
            (&["R-1", "R-2", "R-3"], "R-1, R-2, R-3"),
            (&["R-2", "R-1"], "R-2, R-1"),
        ] {
            let error = StartError::ParentTexts {
                item: "P-001".into(),
                expected: vec!["R-1".into(), "R-2".into()],
                got: ids.iter().map(|id| id.to_string()).collect(),
            };
            let want = format!(
                "the parent texts do not match the parents of plan item P-001: expected [R-1, R-2], got [{got}]"
            );
            assert_eq!(error.to_string(), want);
            assert_refused(reviewer(), "U-001", ids, error);
        }
    }

    #[test]
    fn item_without_parents_is_refused() {
        let error = StartError::NoParents("P-002".into());
        assert_eq!(error.to_string(), "plan item P-002 has no parents");
        assert_refused(reviewer(), "U-002", &[], error);
    }

    #[test]
    fn parent_texts_for_an_item_without_parents_are_a_mismatch() {
        let error = StartError::ParentTexts {
            item: "P-002".into(),
            expected: Vec::new(),
            got: vec!["R-1".into()],
        };
        assert!(error.to_string().ends_with("expected [], got [R-1]"));
        assert_refused(reviewer(), "U-002", &["R-1"], error);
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
