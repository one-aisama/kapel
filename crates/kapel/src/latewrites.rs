//! Commits what a session wrote to the main checkout after its step, or asks the owner about it.

use std::path::Path;

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_project::description::Description;
use kapel_project::localproject::parse_project;
use kapel_project::retelling::Retelling;
use kapel_project::skeletongate::derive_gate;
use kapel_project::stepcheck::Evidence;
use kapel_project::steplog::progress;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_wire::reqtopics::uncovered_topics;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::word::words_from_events;
use kapel_word::{InboxItem, InboxKind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::corehold;
use crate::dirtyaction::{Place, discard_files};
use crate::projectfiles::read_local;
use crate::recover::program_event;
use crate::remoteclone::core_git;
use crate::retellask;
use crate::seedfolder::AS_KAPEL;
use crate::stepattempt::UNITS_EXCLUDE;
use crate::stepkeeper::latest_creation;
use crate::stepmail::Judged;
use crate::stepnotes::NO_REPORT;
use crate::viewpending::pending;
use crate::wire_steps::{evidence_file, form_report, stack_record};

const HELD: &str = "late_writes_held";
const HANDLED: &str = "late_answer_handled";
pub(crate) const OPTIONS: [&str; 2] = ["Have the session fix them", "Restore the last committed version"];
const STRUCTURE: &str = ".kapel/template/structure.toml";

pub(crate) fn item_id(project: &str) -> String {
    format!("dirty-main-late-{project}")
}

pub(crate) fn confirm_id(project: &str) -> String {
    format!("dirty-main-late-confirm-{project}")
}

fn requirements_path(repo: &Path) -> String {
    let committed = || {
        let text = core_git(repo, &["show", "HEAD:.kapel/project.toml"]).ok()?;
        parse_project(&String::from_utf8(text).ok()?).ok()
    };
    let file = read_local(repo).ok().map(|(_, file)| file).or_else(committed);
    file.map_or_else(|| "docs/requirements.md".into(), |file| file.requirements)
}

pub(crate) fn split(events: &[Recorded], project: &str, repo: &Path, files: &[String]) -> (Vec<String>, Vec<String>) {
    if latest_creation(events, project).is_none() {
        return (Vec::new(), files.to_vec());
    }
    let requirements = requirements_path(repo);
    let written = |file: &String| {
        let step_file = file.starts_with(".kapel/") && !file.starts_with(".kapel/units/") && file.ends_with(".toml");
        *file == requirements || step_file
    };
    files.iter().cloned().partition(written)
}

fn dirty(repo: &Path) -> Result<Vec<String>, String> {
    let requirements = format!(":(literal){}", requirements_path(repo));
    let args = ["status", "--porcelain", "-z", "-uall", "--no-renames", "--"];
    let specs = [requirements.as_str(), ":(glob).kapel/**/*.toml", UNITS_EXCLUDE];
    let out = core_git(repo, &[&args[..], &specs].concat())?;
    Ok(String::from_utf8_lossy(&out)
        .split_terminator('\0')
        .filter_map(|entry| Some(entry.split_at_checked(3)?.1.to_owned()))
        .collect())
}

fn check(events: &[Recorded], project: &str, repo: &Path, files: &[String]) -> Result<(), String> {
    let requirements = requirements_path(repo);
    files.iter().try_for_each(|file| {
        check_one(events, project, repo, &requirements, file).map_err(|why| format!("{file}: {why}"))
    })
}

fn check_one(events: &[Recorded], project: &str, repo: &Path, requirements: &str, file: &str) -> Result<(), String> {
    let read = |name: &str| std::fs::read_to_string(repo.join(name)).map_err(|error| error.to_string());
    if file == requirements {
        let text = read(file)?;
        let report = form_report(events, project, repo, &text)?;
        if report.exit_code() != 0 {
            return Err(format!("the form check is red\n{report}"));
        }
        let uncovered = uncovered_topics(events, project, &text).map_err(|error| error.to_string())?;
        return uncovered.first().map_or(Ok(()), |topic| {
            Err(format!(
                "no requirement names the topic {topic} and no line says it is not relevant"
            ))
        });
    }
    match file.strip_prefix(".kapel/template/").unwrap_or(file) {
        ".kapel/project.toml" => read_local(repo).map(drop),
        "description.toml" => {
            let description = evidence_file(repo, "description.toml", toml::from_str::<Description>)?;
            let why = || format!("{:?}", description.problems());
            passed(Evidence::Description(&description), why)
        }
        "principles.toml" => {
            let principles = corehold::principles(repo)?;
            corehold::overview_refusal(events, project, repo, &principles).map_or(Ok(()), Err)?;
            let settings = settings_from_events(events, project).map_err(|error| error.to_string())?;
            let evidence = Evidence::Principles {
                principles: &principles,
                code_rules: None,
                settings: &settings,
            };
            passed(evidence, || "no principle, or the rules core is over its limit".into())
        }
        "retelling.toml" => {
            let retelling = evidence_file(repo, "retelling.toml", toml::from_str::<Retelling>)?;
            retellask::refusal(events, project, &read(requirements)?, &retelling).map_or(Ok(()), Err)
        }
        "stack.toml" => {
            let stack = stack_record(repo, events, project)?;
            let words = words_from_events(events);
            stack.disagreement(project, &words).map_or(Ok(()), Err)?;
            let evidence = Evidence::Stack {
                project,
                record: &stack,
                words: &words,
            };
            passed(evidence, || format!("{:?}", stack.problems()))
        }
        "skeleton.toml" => derive_gate(&read(file)?)
            .map(drop)
            .map_err(|error| format!("{error:?}")),
        _ => toml::from_str::<toml::Table>(&read(file)?)
            .map(drop)
            .map_err(|error| error.to_string()),
    }
}

fn passed(evidence: Evidence, why: impl FnOnce() -> String) -> Result<(), String> {
    let refused = || format!("the check of step {} refuses it: {}", evidence.step().label(), why());
    evidence.passes().then_some(()).ok_or_else(refused)
}

fn commit(events: &[Recorded], project: &str, repo: &Path, files: &[String]) -> Result<(), String> {
    let message = match (files.contains(&requirements_path(repo)), pending(events, project)) {
        (true, Some(view)) => format!("requirements: the owner's view {}, waiting for review", view.id),
        (true, None) => "requirements: edited after its step".into(),
        (false, _) => "Kapel step files".into(),
    };
    let paths: Vec<String> = files.iter().map(|file| format!(":(literal){file}")).collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    core_git(repo, &[&["add", "-A", "--"][..], &paths].concat())?;
    let args = ["commit", "-q", "-m", &message, "--"];
    core_git(repo, &[&AS_KAPEL[..], &args, &paths].concat()).map(drop)
}

pub(crate) fn settle(core: &mut Core, folder: &Path, project: &str) -> Result<(), String> {
    let events = core.events_after(0);
    let done = progress(project, events).next().is_none();
    let view = pending(events, project).is_some();
    if !view && (!done || latest_creation(events, project).is_none()) {
        return Ok(());
    }
    let repo = folder.canonicalize().map_err(|error| error.to_string())?;
    let requirements = requirements_path(&repo);
    let all = dirty(&repo)?;
    let mine = |file: &&String| *file != STRUCTURE && (done || **file == requirements);
    let files: Vec<String> = all.iter().filter(mine).cloned().collect();
    if files.is_empty() {
        if all.is_empty() {
            withdraw(core, project);
        }
        return Ok(());
    }
    match check(events, project, &repo, &files) {
        Ok(()) => {
            commit(events, project, &repo, &files)?;
            withdraw(core, project);
        }
        Err(why) if !answered_with(events, project, &digest(&repo, &files), &["kept"]) => {
            ask(core, &repo, project, &files, Some(&why));
        }
        Err(_) => {}
    }
    Ok(())
}

pub(crate) fn hold(core: &mut Core, repo: &Path, project: &str, files: &[String]) {
    if is_waiting(core, &item_id(project)) || is_waiting(core, &confirm_id(project)) {
        return;
    }
    let now = dirty(repo).unwrap_or_default();
    let files: Vec<String> = files.iter().filter(|file| now.contains(file)).cloned().collect();
    let events = core.events_after(0);
    if files.is_empty() || answered_with(events, project, &digest(repo, &files), &["fix", "kept"]) {
        return;
    }
    let why = check(events, project, repo, &files).err();
    ask(core, repo, project, &files, why.as_deref());
}

fn digest(repo: &Path, files: &[String]) -> String {
    let mut hash = Sha256::new();
    for file in files {
        hash.update(file);
        hash.update(Sha256::digest(std::fs::read(repo.join(file)).unwrap_or_default()));
    }
    format!("{:x}", hash.finalize())
}

fn answered_with(events: &[Recorded], project: &str, digest: &str, results: &[&str]) -> bool {
    events.iter().map(Recorded::event).any(|event| {
        let data = event.data.as_ref();
        event.project == project
            && event.kind == HANDLED
            && data
                .is_some_and(|data| data["digest"] == digest && results.iter().any(|result| data["result"] == *result))
    })
}

fn is_waiting(core: &Core, id: &str) -> bool {
    let waiting = waiting_from_events(core.events_after(0));
    waiting.iter().any(|item| item.id == id)
}

fn ask(core: &mut Core, repo: &Path, project: &str, files: &[String], why: Option<&str>) {
    if is_waiting(core, &confirm_id(project)) {
        return;
    }
    let mut title = format!(
        "Uncommitted files the session wrote are in the main checkout: {}",
        files.join(", ")
    );
    if let Some(why) = why {
        title = format!("{title}\n{why}");
    }
    let id = item_id(project);
    let waiting = waiting_from_events(core.events_after(0));
    if let Some(old) = waiting.iter().find(|item| item.id == id) {
        if old.title == title {
            return;
        }
        take_back(core, project, &id, "the files changed");
    }
    record(
        core,
        project,
        HELD,
        json!({"files": files, "digest": digest(repo, files)}),
    );
    add_item(core, project, &id, &title, &OPTIONS);
}

fn add_item(core: &mut Core, project: &str, id: &str, title: &str, options: &[&str]) {
    match InboxItem::new(id, project, InboxKind::CenterQuestion, title, project) {
        Ok(mut item) => {
            item.options = options.iter().map(|option| (*option).to_owned()).collect();
            if let Err(error) = record_item(core, &item) {
                eprintln!("kapel: cannot tell the owner about the files of a session: {error}");
            }
        }
        Err(error) => eprintln!("kapel: cannot tell the owner about the files of a session: {error}"),
    }
}

fn record(core: &mut Core, project: &str, kind: &str, data: Value) {
    let mut event = program_event(project, kind, None);
    event.data = Some(data);
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

fn take_back(core: &mut Core, project: &str, id: &str, reason: &str) {
    if let Err(error) = record_withdrawal(core, project, id, reason) {
        eprintln!("kapel: an item is not withdrawn: {error}");
    }
}

pub(crate) fn withdraw(core: &mut Core, project: &str) {
    for id in [item_id(project), confirm_id(project)] {
        if is_waiting(core, &id) {
            take_back(core, project, &id, "the files of the session are committed or restored");
        }
    }
}

pub(crate) fn withdraw_if_clean(core: &mut Core, repo: &Path, project: &str) {
    if dirty(repo).is_ok_and(|files| files.is_empty()) {
        withdraw(core, project);
    }
}

pub(crate) fn answered(core: &mut Core, folder: &Path, project: &str) -> Option<(String, Judged)> {
    let events = core.events_after(0);
    let answers = |id: String| -> Vec<Option<u64>> {
        (events.iter().map(Recorded::event))
            .filter(|e| e.kind == "inbox_item_answered")
            .filter_map(|e| e.data.as_ref().filter(|data| data["item_id"] == id))
            .map(|data| data["choice"].as_u64())
            .collect()
    };
    let handled = |key: &str, n: usize| {
        let mut of_project = events.iter().map(Recorded::event).filter(|e| e.project == project);
        of_project.any(|e| e.kind == HANDLED && e.data.as_ref().is_some_and(|data| data[key] == n))
    };
    let (choices, confirms) = (answers(item_id(project)), answers(confirm_id(project)));
    let choice = choices
        .last()
        .copied()
        .flatten()
        .filter(|_| !handled("answer", choices.len()));
    let confirm = confirms
        .last()
        .copied()
        .flatten()
        .filter(|_| !handled("confirm", confirms.len()));
    if choice.is_none() && confirm.is_none() {
        return None;
    }
    let repo = folder.canonicalize().ok()?;
    let held = (events.iter().rev().map(Recorded::event))
        .find(|e| e.project == project && e.kind == HELD)
        .and_then(|e| e.data.as_ref()?["files"].as_array().cloned())
        .unwrap_or_default();
    let now = dirty(&repo).unwrap_or_default();
    let files: Vec<String> = (held.iter().filter_map(Value::as_str))
        .map(str::to_owned)
        .filter(|file| now.contains(file))
        .collect();
    let digest = digest(&repo, &files);
    if let Some(confirm) = confirm {
        let result = match confirm {
            0 if files.is_empty() => "discarded",
            0 => match discard_files(&Place::Local(&repo), &files) {
                Ok(()) => "discarded",
                Err(error) => {
                    let why = format!("They could not be restored: {error}");
                    ask(core, &repo, project, &files, Some(&why));
                    "failed"
                }
            },
            _ => "kept",
        };
        let data = json!({"confirm": confirms.len(), "result": result, "digest": &digest});
        record(core, project, HANDLED, data);
    }
    let mut told = None;
    if let Some(choice) = choice {
        let result = if choice == 1 {
            let title = "Restore the last committed version of the files and lose the session's changes for good?";
            let options = ["Yes, restore them - it cannot be undone", "No, keep them"];
            add_item(core, project, &confirm_id(project), title, &options);
            "asked"
        } else if files.is_empty() {
            "committed"
        } else {
            let events = core.events_after(0);
            match check(events, project, &repo, &files).and_then(|()| commit(events, project, &repo, &files)) {
                Ok(()) => "committed",
                Err(why) => {
                    let text = format!(
                        "Files you wrote after your step are not committed: {}.\n{why}\n\
                         Fix them; the program commits them when your turn ends.\n{NO_REPORT}",
                        files.join(", ")
                    );
                    told = Some((text, Judged::now(files.iter().map(|file| repo.join(file)))));
                    "fix"
                }
            }
        };
        let data = json!({"answer": choices.len(), "result": result, "digest": &digest});
        record(core, project, HANDLED, data);
    }
    told
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::host::Host;
    use crate::stepkeeper::StepKeeper;
    use crate::wire_rebaseline::tests::{based, core_of, stand_in, who};
    use crate::wire_steps::tests::Dir;
    use kapel_env::change::Actor;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_project::baselinelog::entries;
    use kapel_project::steplog::step_event;
    use kapel_project::template::Step;
    use kapel_reqs::{doc, view};
    use kapel_runs::local::Limiter;
    use kapel_system::record::Author;
    use kapel_system::system::System;
    use kapel_wire::projectlife::switch_project_system;
    use kapel_wire::systemword::{Asked, create_system};
    use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
    use std::time::{Duration, Instant};

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    const REQUIREMENTS: &str = "requirements.md";
    const RETELLING: &str = ".kapel/template/retelling.toml";
    const VIEW: &str =
        "### R-001 Add\n- What: a task is added\n- Check: test: add one\n- Source: notes\n- Origin: owner's view\n";

    fn finished(tag: &str, session: bool) -> Result<(Dir, Core), Box<dyn std::error::Error>> {
        let dir = Dir::new(tag)?;
        std::fs::write(dir.0.join(REQUIREMENTS), VIEW)?;
        core_git(&dir.0, &["init", "-q", "-b", "main"])?;
        core_git(&dir.0, &["add", "--", ".kapel", "plan.toml", REQUIREMENTS])?;
        core_git(&dir.0, &[&AS_KAPEL[..], &["commit", "-q", "-m", "first"]].concat())?;
        based(&dir, "old")?;
        let mut core = core_of(&dir)?;
        if session {
            let data = json!({"number": "creation-1"});
            record(&mut core, "demo", "session_created", data);
        }
        for step in Step::all().into_iter().skip_while(|step| *step != Step::Stack) {
            core.record(step_event("demo", step, who()))?;
        }
        Ok((dir, core))
    }

    fn require_zebra(core: &mut Core) -> Outcome {
        let author = Who {
            role: kapel_model::Role::Center,
            session: Some("s1".into()),
            ..who()
        };
        let author = Author::new(author).map_err(|e| format!("{e:?}"))?;
        let asked = Asked {
            project: "demo",
            actor: &Actor::Center,
            author: &author,
        };
        let setting = "name = 'req_characteristics'\ngroup = 'requirements'\ndomain = { values = ['off', 'on'] }\n\
                       default = 'on'\nreason = 'test'";
        let topics = "kind = 'topics'\n[[topic]]\nname = 'zebra'\naliases = []";
        let element = |id: &str, kind, text: &str| Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: true,
            text: text.into(),
        };
        let system = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: vec![
                    element("req_characteristics", ElementKind::Setting, setting),
                    element("topics", ElementKind::Data, topics),
                ],
                docs: vec![],
            },
        };
        create_system(core, asked, system).map_err(|e| format!("{e:?}"))?;
        let owner = Who {
            role: kapel_model::Role::Owner,
            ..who()
        };
        switch_project_system(core, "demo", owner, "web")?;
        Ok(())
    }

    fn confirm_view(core: &mut Core) -> Outcome {
        let block = doc::parse(VIEW).remove(0);
        let subject = Subject {
            project: "demo".into(),
            target: view::target(&block).ok_or("target")?,
        };
        let yes = OwnerWord::new(WordKind::View, "yes".into(), subject, 1, Some(Verdict::Yes), None, None)
            .map_err(|e| format!("{e:?}"))?;
        kapel_wire::word::record_word(core, &yes)?;
        Ok(())
    }

    fn keeper(dir: &Dir) -> Result<StepKeeper, Box<dyn std::error::Error>> {
        let claude = stand_in(&dir.0, "pass")?.claude;
        Ok(StepKeeper::new(dir.0.clone(), claude, Limiter::default()))
    }

    fn until(keeper: &mut StepKeeper, core: &mut Core, done: impl Fn(&StepKeeper, &Core) -> bool) -> Outcome {
        let (host, end) = (Host::new()?, Instant::now() + Duration::from_secs(60));
        while !done(keeper, core) {
            assert!(Instant::now() < end, "the keeper does not get there");
            keeper.advance(core, "demo", &host)?;
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    fn items(core: &Core) -> Vec<(String, String)> {
        let waiting = waiting_from_events(core.events_after(0));
        waiting.into_iter().map(|item| (item.id, item.title)).collect()
    }

    fn answer(core: &mut Core, item: &str, choice: u64) {
        record(
            core,
            "demo",
            "inbox_item_answered",
            json!({"item_id": item, "choice": choice}),
        );
    }

    fn clean(dir: &Dir) -> Result<bool, String> {
        dirty(&dir.0).map(|files| files.is_empty())
    }

    #[test]
    fn a_refused_rebaseline_goes_to_the_session_and_its_topic_line_passes_it() -> Outcome {
        let (dir, mut core) = finished("late-rebaseline", true)?;
        require_zebra(&mut core)?;
        confirm_view(&mut core)?;
        let mut keeper = keeper(&dir)?;
        let refused = |keeper: &StepKeeper| {
            let mail = keeper.mail("creation-1");
            mail.iter()
                .any(|text| text.contains("no requirement names the topic zebra"))
        };
        until(&mut keeper, &mut core, |k, _| refused(k))?;
        assert!(keeper.mail("creation-1").iter().any(|text| text.contains(NO_REPORT)));
        std::fs::write(dir.0.join(REQUIREMENTS), format!("{VIEW}- Topic: zebra\n"))?;
        keeper.turn_ended("creation-1");
        until(&mut keeper, &mut core, |_, c| {
            entries("demo", c.events_after(0)).len() == 2
        })?;
        assert!(!refused(&keeper), "a stale refusal stays queued");
        assert!(clean(&dir)?);
        assert!(items(&core).iter().all(|(id, _)| *id != item_id("demo")));
        Ok(())
    }

    #[test]
    fn a_refused_rebaseline_without_a_creation_session_is_an_owner_item() -> Outcome {
        let (dir, mut core) = finished("late-no-session", false)?;
        require_zebra(&mut core)?;
        confirm_view(&mut core)?;
        let mut keeper = keeper(&dir)?;
        let refusal = |c: &Core| {
            let mut found = items(c).into_iter();
            found.find(|(id, _)| id.starts_with("rebaseline-refused/demo/"))
        };
        until(&mut keeper, &mut core, |_, c| refusal(c).is_some())?;
        let (_, title) = refusal(&core).ok_or("item")?;
        assert!(title.starts_with("The re-baseline review was refused") && title.contains("zebra"));
        assert!(!title.contains(NO_REPORT) && !title.contains("Fix these requirements"));
        std::fs::write(dir.0.join(REQUIREMENTS), format!("{VIEW}- Topic: zebra\n"))?;
        core_git(
            &dir.0,
            &[&AS_KAPEL[..], &["commit", "-qam", "requirements: topic"]].concat(),
        )?;
        until(&mut keeper, &mut core, |_, c| {
            entries("demo", c.events_after(0)).len() == 2 && refusal(c).is_none()
        })
    }

    #[test]
    fn a_late_write_the_step_check_refuses_is_not_committed() -> Outcome {
        let description = "task = ' '\ngoal = 'g'\nin_scope = ['a']\nout_of_scope = ['b']\nconstraints = ['c']\n\
                           unclear = []\n\
                           scenarios = [{ text = 't', check = 'c' }]";
        let cases = [
            ("description", description, "MissingTask"),
            ("principles", "principles = []", "no principle"),
        ];
        for (name, text, why) in cases {
            let (dir, mut core) = finished(&format!("late-{name}"), true)?;
            std::fs::write(dir.0.join(format!(".kapel/template/{name}.toml")), text)?;
            settle(&mut core, &dir.0, "demo")?;
            let found = items(&core);
            assert!(found.len() == 1 && found[0].1.contains(why), "{found:?}");
            assert!(!clean(&dir)?);
        }
        Ok(())
    }

    #[test]
    fn a_passing_late_write_is_committed_without_an_item() -> Outcome {
        let (dir, mut core) = finished("late-pass", true)?;
        std::fs::write(dir.0.join(REQUIREMENTS), VIEW.replace("is added", "is kept"))?;
        std::fs::write(dir.0.join(RETELLING), "number = 2\ntext = \"a list\"")?;
        settle(&mut core, &dir.0, "demo")?;
        assert!(clean(&dir)? && items(&core).is_empty());
        let subject = core_git(&dir.0, &["log", "-1", "--format=%s"])?;
        assert_eq!(
            String::from_utf8(subject)?.trim(),
            "requirements: edited after its step"
        );
        Ok(())
    }

    #[test]
    fn a_refused_late_write_is_one_item_whose_options_are_carried_out() -> Outcome {
        let (dir, mut core) = finished("late-item", true)?;
        let file = dir.0.join(RETELLING);
        let committed = std::fs::read_to_string(&file)?;
        let broken = || std::fs::write(&file, "number = [");
        broken()?;
        for _ in 0..2 {
            settle(&mut core, &dir.0, "demo")?;
        }
        let found = items(&core);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, item_id("demo"));
        assert!(found[0].1.contains(RETELLING) && found[0].1.contains("expected"));
        let added = core.events_after(0).iter().map(Recorded::event);
        let options = added
            .filter(|e| e.kind == "inbox_item_added")
            .find_map(|e| e.data.clone());
        assert_eq!(options.ok_or("item")?["options"], json!(OPTIONS));
        assert!(!clean(&dir)?);
        answer(&mut core, &item_id("demo"), 0);
        let (text, _) = answered(&mut core, &dir.0, "demo").ok_or("nothing is told")?;
        assert!(text.contains(RETELLING) && text.contains(NO_REPORT));
        assert!(answered(&mut core, &dir.0, "demo").is_none());
        std::fs::write(&file, "number = 2\ntext = \"a list\"")?;
        settle(&mut core, &dir.0, "demo")?;
        assert!(clean(&dir)? && items(&core).is_empty());
        for keep in [1, 0] {
            broken()?;
            settle(&mut core, &dir.0, "demo")?;
            answer(&mut core, &item_id("demo"), 1);
            assert!(answered(&mut core, &dir.0, "demo").is_none());
            assert_eq!(items(&core)[0].0, confirm_id("demo"));
            assert_eq!(std::fs::read_to_string(&file)?, "number = [");
            answer(&mut core, &confirm_id("demo"), keep);
            assert!(answered(&mut core, &dir.0, "demo").is_none());
            settle(&mut core, &dir.0, "demo")?;
            assert!(items(&core).is_empty());
            assert_eq!(clean(&dir)?, keep == 0);
        }
        assert_ne!(std::fs::read_to_string(&file)?, committed);
        Ok(())
    }

    #[test]
    fn a_blocked_merge_raises_the_item_and_the_notice_at_once() -> Outcome {
        let (dir, mut core) = finished("late-merge", true)?;
        std::fs::write(dir.0.join(REQUIREMENTS), VIEW.replace("is added", "is kept"))?;
        std::fs::write(dir.0.join("own.txt"), "owner")?;
        let files = [REQUIREMENTS.to_owned(), "own.txt".to_owned()];
        record(&mut core, "demo", "merge_blocked", json!({"files": &files}));
        for _ in 0..2 {
            crate::mergestack::tell(&mut core, &dir.0, "demo", &files);
        }
        let found = items(&core);
        assert_eq!(found.len(), 2);
        assert!(found[0].0 == item_id("demo") && found[0].1.contains(REQUIREMENTS));
        assert!(!found[0].1.contains("own.txt"));
        assert_eq!(found[1].0, "dirty-main-demo");
        assert!(found[1].1.contains("own.txt") && !found[1].1.contains(REQUIREMENTS));
        let listed = kapel_pages::notices::notifications(core.events_after(0), 0);
        assert_eq!(listed.len(), 2);
        let late = format!("inbox/{}", item_id("demo"));
        let late = listed.iter().find(|item| item.id == late).ok_or("not listed")?;
        assert_eq!(late.options, OPTIONS);
        settle(&mut core, &dir.0, "demo")?;
        assert_eq!(items(&core).len(), 1);
        Ok(())
    }
}
