//! Tests of the owner's word on a recovered view that changes after the confirmation (R-111).

use super::*;
use crate::viewrebase::ViewRebase;
use crate::wire_projectcli::raise_item;
use crate::wire_rebaseline::record_rebaseline;
use crate::wire_rebaseline::tests::stand_in;
use crate::wire_register::register_event;
use crate::wire_steps::tests::{Dir, who};
use crate::wire_steps::{StepEnv, record_step};
use kapel_link::Reply;
use kapel_pages::{answer::answer, live::Live};
use kapel_project::baselinelog;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct NoLive;

impl Live for NoLive {}

type Outcome = Result<(), Box<dyn std::error::Error>>;

const OLD: &str = "tasks are kept in a file";

fn requirements(first: &str, second: bool) -> String {
    let block = |id: &str, name: &str, what: &str| {
        format!("### {id} {name}\n- What: {what}\n- Check: test: {name}\n- Source: notes\n- Origin: owner's view\n")
    };
    let second = if second {
        block("R-002", "List", "tasks are listed")
    } else {
        String::new()
    };
    format!("{}{second}", block("R-001", "Add", first))
}

fn recovered(items: &[(&str, &str)], linked: bool) -> String {
    let item = |(id, text): &(&str, &str)| {
        let named = match *id {
            "RC-001" if linked => "requirement = \"R-001\"\n",
            "RC-002" if linked => "requirement = \"R-002\"\n",
            _ => "",
        };
        format!("[[req]]\nid = \"{id}\"\ntext = \"{text}\"\nmark = \"assumed\"\ncode = [\"a.rs:1\"]\n{named}")
    };
    items.iter().map(item).collect()
}

const ENTRIES: [(&str, &str); 3] = [
    ("RC-001", "a task is added"),
    ("RC-002", "tasks are listed"),
    ("RC-003", OLD),
];

struct Project {
    dir: Dir,
    core: Core,
    env: StepEnv,
    linked: bool,
}

impl Project {
    /// An Existing project whose retelling is shown, not yet answered.
    fn shown(tag: &str) -> Result<Self, Box<dyn std::error::Error>> {
        Self::shown_linked(tag, true)
    }

    fn shown_linked(tag: &str, linked: bool) -> Result<Self, Box<dyn std::error::Error>> {
        let dir = Dir::new(tag)?;
        let mut core = Core::open(&dir.0.join("view.jsonl"))?;
        let (_, registered) = register_event(&[], "demo", ProjectKind::Existing, who())?.ok_or("registered")?;
        core.record(registered)?;
        core.record(Event {
            kind: "project_created".into(),
            data: None,
            ..step_event("demo", Step::Description, who())
        })?;
        for step in [Step::Description, Step::Principles, Step::Requirements] {
            core.record(step_event("demo", step, who()))?;
        }
        let env = stand_in(&dir.0, "pass")?;
        let mut project = Self { dir, core, env, linked };
        project.write(&requirements("a task is added", true), &ENTRIES)?;
        project.git(&["init", "-q"])?;
        project.commit()?;
        raise_item(&mut project.core, &project.dir.0, Step::ViewConfirmation)?;
        Ok(project)
    }

    /// The same with the owner's yes on the retelling, so the base version is the next step.
    fn confirmed(tag: &str) -> Result<Self, Box<dyn std::error::Error>> {
        Self::shown(tag)?.said_yes()
    }

    fn said_yes(self) -> Result<Self, Box<dyn std::error::Error>> {
        let mut project = self;
        project.answer(Reply::Yes { text: "yes".into() })?;
        project.step(Step::ViewConfirmation)?;
        Ok(project)
    }

    fn write(&self, requirements: &str, entries: &[(&str, &str)]) -> Outcome {
        std::fs::write(self.dir.0.join("requirements.md"), requirements)?;
        std::fs::write(
            self.dir.0.join(".kapel/recovered.toml"),
            recovered(entries, self.linked),
        )?;
        Ok(())
    }

    fn git(&self, args: &[&str]) -> Outcome {
        let who = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@localhost",
            "-c",
            "commit.gpgsign=false",
        ];
        let done = Command::new("git")
            .args(who)
            .args(args)
            .current_dir(&self.dir.0)
            .output()?;
        assert!(done.status.success(), "git {args:?}");
        Ok(())
    }

    fn commit(&self) -> Outcome {
        self.git(&["add", "requirements.md"])?;
        self.git(&["commit", "-q", "--allow-empty", "-m", "text"])
    }

    fn step(&mut self, step: Step) -> Result<(), String> {
        let event = record_step(&self.dir.0, self.core.events_after(0), who(), step, &self.env)?;
        self.core.record(event).map(drop).map_err(|e| format!("{e:?}"))
    }

    fn raise(&mut self) -> Result<(), String> {
        raise_item(&mut self.core, &self.dir.0, Step::BaseVersion)
    }

    fn titles(&self) -> Vec<String> {
        let waiting = waiting_from_events(self.core.events_after(0));
        waiting.into_iter().map(|item| item.title).collect()
    }

    fn answer(&mut self, reply: Reply) -> Outcome {
        let waiting = waiting_from_events(self.core.events_after(0));
        assert_eq!(waiting.len(), 1, "{:?}", self.titles());
        let id = format!("inbox/{}", waiting[0].id);
        answer(&mut self.core, &mut NoLive, &id, &reply, 1).map_err(|e| format!("{e:?}"))?;
        Ok(())
    }

    fn word(&self) -> Result<(), String> {
        recovered_view_word(self.core.events_after(0), "demo", &self.dir.0)
    }
}

fn yes() -> Reply {
    Reply::Yes { text: "yes".into() }
}

fn changed_entry() -> [(&'static str, &'static str); 3] {
    [ENTRIES[0], ENTRIES[1], ("RC-003", "tasks are kept in a database")]
}

#[test]
fn the_yes_on_a_changed_requirement_is_the_word_on_the_new_view() -> Outcome {
    let mut project = Project::confirmed("view-changed")?;
    let entries = [("RC-001", "a task is added at the end"), ENTRIES[1], ENTRIES[2]];
    project.write(&requirements("a task is added at the end", true), &entries)?;
    project.commit()?;
    std::fs::write(
        project.dir.0.join(".kapel/template/retelling.toml"),
        "number = 2\ntext = \"another list\"",
    )?;
    let refused = project.step(Step::BaseVersion).err().unwrap_or_default();
    assert!(
        refused.contains("R-001: waits") && !refused.contains(NO_WORD),
        "{refused}"
    );
    project.raise()?;
    assert!(project.titles()[0].starts_with("R-001 Add:"), "{:?}", project.titles());
    project.answer(yes())?;
    project.step(Step::BaseVersion)?;
    assert_eq!(project.titles(), Vec::<String>::new());
    Ok(())
}

#[test]
fn a_change_of_a_requirement_hides_nothing_about_an_unlinked_entry_of_its_number() -> Outcome {
    let mut project = Project::shown_linked("view-unlinked", false)?.said_yes()?;
    let entries = [("RC-001", "a task is added at the end"), ENTRIES[1], ENTRIES[2]];
    project.write(&requirements("a task is added at the end", true), &entries)?;
    project.commit()?;
    let refused = project.step(Step::BaseVersion).err().unwrap_or_default();
    assert!(refused.contains(NO_WORD), "{refused}");
    project.raise()?;
    project.answer(yes())?;
    project.raise()?;
    let want = format!("{TITLE}\nchanged RC-001: a task is added => a task is added at the end");
    assert_eq!(project.titles(), [want]);
    Ok(())
}

#[test]
fn another_difference_gets_one_item_that_shows_it_and_its_yes_passes() -> Outcome {
    let mut project = Project::confirmed("view-other")?;
    project.write(&requirements("a task is added", true), &changed_entry())?;
    let refused = project.step(Step::BaseVersion).err().unwrap_or_default();
    assert!(refused.contains(NO_WORD), "{refused}");
    project.raise()?;
    project.raise()?;
    let want = format!("{TITLE}\nchanged RC-003: {OLD} => tasks are kept in a database");
    assert_eq!(project.titles(), [want]);
    project.answer(yes())?;
    project.raise()?;
    assert_eq!(project.titles(), Vec::<String>::new());
    project.step(Step::BaseVersion)?;
    project.write(&requirements("a task is added", true), &ENTRIES)?;
    assert!(project.word().is_err(), "the yes replaced the earlier view");
    Ok(())
}

#[test]
fn a_no_is_not_asked_again_and_the_refusal_holds_the_reason() -> Outcome {
    let mut project = Project::confirmed("view-no")?;
    project.write(&requirements("a task is added", true), &[ENTRIES[0], ENTRIES[1]])?;
    let rebaseline = |project: &mut Project| {
        record_rebaseline(&project.dir.0, &mut project.core, who(), "more", "needed", &project.env)
            .err()
            .unwrap_or_default()
    };
    rebaseline(&mut project);
    assert_eq!(project.titles(), [format!("{TITLE}\nremoved RC-003: {OLD}")]);
    project.answer(Reply::No {
        reason: "the file stays".into(),
    })?;
    let refused = rebaseline(&mut project);
    assert!(
        refused.contains(NO_WORD) && refused.ends_with("the owner said no: the file stays"),
        "{refused}"
    );
    assert_eq!(project.titles(), Vec::<String>::new());
    Ok(())
}

#[test]
fn a_removed_view_requirement_is_a_difference() -> Outcome {
    let mut project = Project::confirmed("view-removed")?;
    project.write(&requirements("a task is added", false), &ENTRIES)?;
    assert!(project.word().is_err());
    project.raise()?;
    let want = format!("{TITLE}\nremoved requirement R-002: List: tasks are listed");
    assert_eq!(project.titles(), [want]);
    Ok(())
}

#[test]
fn a_journal_without_the_snapshot_gets_the_plain_item_and_its_yes_passes() -> Outcome {
    let mut project = Project::shown("view-old")?;
    project.answer(yes())?;
    let mut old = Core::open(&project.dir.0.join("old.jsonl"))?;
    for recorded in project.core.events_after(0) {
        let mut event = recorded.event().clone();
        if let Some(data) = event.data.as_mut().and_then(serde_json::Value::as_object_mut) {
            data.remove("recovered");
            data.remove("owner_views");
        }
        old.record(event)?;
    }
    project.core = old;
    project.step(Step::ViewConfirmation)?;
    project.write(&requirements("a task is added", true), &changed_entry())?;
    assert_eq!(project.word(), Ok(()), "the yes on the current retelling still counts");
    std::fs::write(
        project.dir.0.join(".kapel/template/retelling.toml"),
        "number = 2\ntext = \"another list\"",
    )?;
    project.raise()?;
    assert_eq!(project.titles(), [TITLE]);
    project.answer(yes())?;
    assert_eq!(project.word(), Ok(()));
    Ok(())
}

#[test]
fn the_rebaseline_after_a_committed_edit_asks_and_goes_on_after_the_yes() -> Outcome {
    let mut project = Project::confirmed("view-desk")?;
    project.step(Step::BaseVersion)?;
    project.write(
        &requirements("a task is added", true).replace("test: Add", "test: add one"),
        &changed_entry(),
    )?;
    project.commit()?;
    let env = Arc::new(stand_in(&project.dir.0, "pass")?);
    let mut desk = ViewRebase::default();
    let mut until = |project: &mut Project, done: &dyn Fn(&Project) -> bool| {
        let end = Instant::now() + Duration::from_secs(10);
        while !done(project) && Instant::now() < end {
            desk.advance(&mut project.core, "demo", &project.dir.0, &env, None, false);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(done(project), "{:?}", project.titles());
    };
    until(&mut project, &|p| !p.titles().is_empty());
    assert!(project.titles()[0].starts_with(TITLE));
    project.answer(yes())?;
    until(&mut project, &|p| !p.titles().is_empty());
    assert!(project.titles()[0].starts_with("R-001 Add:"), "{:?}", project.titles());
    project.answer(yes())?;
    until(&mut project, &|p| {
        baselinelog::entries("demo", p.core.events_after(0)).len() == 2
    });
    assert!(
        project
            .core
            .events_after(0)
            .iter()
            .all(|r| r.event().kind != "rebaseline_refused")
    );
    Ok(())
}
