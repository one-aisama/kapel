//! Tests of the retelling items as the product raises and answers them (R-111, R-026).

use crate::wire_projectcli::raise_item;
use crate::wire_steps::tests::{Dir, walk, who};
use crate::wire_steps::{StepEnv, record_step, waits_for_word};
use kapel_core::core::Core;
use kapel_link::Reply;
use kapel_pages::{answer::answer, live::Live};
use kapel_project::template::Step;
use kapel_runs::local::Limiter;
use kapel_wire::inbox::waiting_from_events;
use kapel_wire::word::words_from_events;
use kapel_word::{Verdict, WordKind};
use std::time::Duration;

struct NoLive;

impl Live for NoLive {}

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn journaled(dir: &Dir) -> Result<Core, Box<dyn std::error::Error>> {
    let mut core = Core::open(&dir.0.join("core.jsonl"))?;
    for recorded in dir.events()? {
        core.record(recorded.event().clone())?;
    }
    Ok(core)
}

fn retelling(number: u32) -> String {
    format!(
        "number = {number}\ntext = \"a list\"\n\n[[open]]\nquestion = \"which?\"\noptions = [\"Left\", \"Right\"]\n"
    )
}

#[test]
fn an_open_point_item_has_three_options_and_the_three_choices_answer_as_stated() -> Outcome {
    let mut dir = Dir::new("retell-open")?;
    walk(&mut dir, Step::ViewConfirmation)?;
    let mut core = journaled(&dir)?;
    let (file, path) = (
        dir.0.join(".kapel/template/retelling.toml"),
        dir.0.join("requirements.md"),
    );
    let requirements = std::fs::read_to_string(&path)?;
    let said = [
        ("Chose \"Left\" for the open point: which?", None),
        ("Chose \"Right\" for the open point: which?", None),
        ("No", Some(Verdict::No)),
    ];
    for (index, (text, verdict)) in said.into_iter().enumerate() {
        std::fs::write(
            &path,
            requirements.replace("a task is added", &format!("a task is added{index}")),
        )?;
        std::fs::write(&file, retelling(u32::try_from(index)? + 1))?;
        raise_item(&mut core, &dir.0, Step::ViewConfirmation)?;
        let items = waiting_from_events(core.events_after(0));
        assert_eq!(items.len(), 1);
        let added = core
            .events_after(0)
            .iter()
            .map(|r| r.event())
            .find(|e| e.kind == "inbox_item_added");
        let data = added.and_then(|e| e.data.clone()).ok_or("no item")?;
        assert_eq!(data["options"], serde_json::json!(["Left", "Right", "No"]));
        assert_eq!(data["recommended"], 0);
        let shown = core
            .events_after(0)
            .iter()
            .filter(|r| r.event().kind == "retelling_shown");
        assert_eq!(shown.count(), index + 1);
        let id = format!("inbox/{}", items[0].id);
        if index == 0 {
            let yes = Reply::Yes { text: "yes".into() };
            assert!(
                format!("{:?}", answer(&mut core, &mut NoLive, &id, &yes, 1)).contains("choose one of the options")
            );
        }
        let choice = Reply::Choice {
            index: u32::try_from(index)?,
            text: "No".into(),
        };
        answer(&mut core, &mut NoLive, &id, &choice, 1).map_err(|e| format!("{e:?}"))?;
        let words = words_from_events(core.events_after(0));
        let last = words.last().ok_or("no word")?;
        assert_eq!((last.kind, last.verdict), (WordKind::View, verdict));
        assert_eq!(last.text, text);
    }
    Ok(())
}

#[test]
fn a_chosen_option_is_told_as_that_choice_and_the_next_version_needs_changed_requirements() -> Outcome {
    let mut dir = Dir::new("retell-choice")?;
    walk(&mut dir, Step::ViewConfirmation)?;
    let mut core = journaled(&dir)?;
    let (file, path) = (
        dir.0.join(".kapel/template/retelling.toml"),
        dir.0.join("requirements.md"),
    );
    std::fs::write(&file, retelling(1))?;
    raise_item(&mut core, &dir.0, Step::ViewConfirmation)?;
    let items = waiting_from_events(core.events_after(0));
    let choice = Reply::Choice {
        index: 1,
        text: "Right".into(),
    };
    answer(&mut core, &mut NoLive, &format!("inbox/{}", items[0].id), &choice, 1).map_err(|e| format!("{e:?}"))?;
    let answered = core
        .events_after(0)
        .iter()
        .map(|r| r.event())
        .find(|e| e.kind == "inbox_item_answered");
    assert_eq!(
        answered.and_then(|e| e.data.as_ref()).map(|d| d["choice"].clone()),
        Some(1.into())
    );
    assert!(waits_for_word(&dir.0, core.events_after(0), Step::ViewConfirmation).is_none());
    let env = StepEnv {
        claude: "claude".into(),
        limiter: Limiter::default(),
        review_timeout: Duration::from_secs(1),
    };
    let told = |core: &Core| record_step(&dir.0, core.events_after(0), who(), Step::ViewConfirmation, &env).err();
    let error = told(&core).ok_or("accepted")?;
    assert!(
        error.contains("Chose \"Right\" for the open point: which?") && !error.contains("said no"),
        "{error}"
    );
    assert!(error.contains("Write it into the requirements file, then write a new retelling version"));
    std::fs::write(&file, retelling(2).replace("a list", "a right list"))?;
    let error = told(&core).ok_or("accepted")?;
    assert!(
        error.contains("write the owner's answers into the requirements file"),
        "{error}"
    );
    let text = std::fs::read_to_string(&path)?;
    std::fs::write(&path, text.replace("a task is added", "a task is added to the right"))?;
    raise_item(&mut core, &dir.0, Step::ViewConfirmation)?;
    assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
    Ok(())
}

#[test]
fn a_no_then_a_new_retelling_on_unchanged_requirements_is_neither_asked_nor_accepted() -> Outcome {
    let mut dir = Dir::new("retell-unchanged")?;
    walk(&mut dir, Step::ViewConfirmation)?;
    let mut core = journaled(&dir)?;
    let (file, path) = (
        dir.0.join(".kapel/template/retelling.toml"),
        dir.0.join("requirements.md"),
    );
    std::fs::write(&file, retelling(1))?;
    raise_item(&mut core, &dir.0, Step::ViewConfirmation)?;
    let items = waiting_from_events(core.events_after(0));
    let no = Reply::No {
        reason: "too vague".into(),
    };
    answer(&mut core, &mut NoLive, &format!("inbox/{}", items[0].id), &no, 1).map_err(|e| format!("{e:?}"))?;
    std::fs::write(&file, retelling(2))?;
    raise_item(&mut core, &dir.0, Step::ViewConfirmation)?;
    assert!(waiting_from_events(core.events_after(0)).is_empty());
    let env = StepEnv {
        claude: "claude".into(),
        limiter: Limiter::default(),
        review_timeout: Duration::from_secs(1),
    };
    let error = record_step(&dir.0, core.events_after(0), who(), Step::ViewConfirmation, &env).err();
    assert!(error.is_some_and(|e| e.contains("write the owner's answers into the requirements file")));
    let text = std::fs::read_to_string(&path)?;
    std::fs::write(&path, text.replace("a task is added", "a task is made"))?;
    assert!(waits_for_word(&dir.0, core.events_after(0), Step::ViewConfirmation).is_some());
    raise_item(&mut core, &dir.0, Step::ViewConfirmation)?;
    assert_eq!(waiting_from_events(core.events_after(0)).len(), 1);
    Ok(())
}
