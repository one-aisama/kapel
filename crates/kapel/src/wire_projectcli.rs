//! Program commands that register a project and record its template steps on the journal of a stopped core (R-108, R-109, R-110).

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::adoptfolder::check_adoptable;
use crate::knownredstart::{record_step_event, tell_start};
use crate::localconfig::local_config_text;
use crate::projectfiles::load_project_or;
use crate::retellshown;
use crate::rulesortstart::{sort_after_step, tell_sorting};
use crate::skeletonknown::event_of;
use crate::structureheld;
use crate::viewconfirmed::raise_recovered;
use crate::wire_rebaseline::{raise_waiting, record_rebaseline, view_waiting};
use crate::wire_register::{ask_core, register_in};
use crate::wire_secrets::secrets;
use crate::wire_steps::{StepEnv, evidence_file, record_step_journaled, structure_target, waits_for_word};
use crate::wire_toolmiss::record_missing_tools;
use kapel_core::channel::UnixStream;
use kapel_core::core::Core;
use kapel_core::failures::core_stopped_cleanly;
use kapel_journal::Who;
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::retelling::Retelling;
use kapel_project::stack::StackRecord;
use kapel_project::steplog::progress;
use kapel_project::template::Step;
use kapel_runs::local::parse_limiter;
use kapel_wire::inbox::{record_item, record_withdrawal, waiting_from_events};
use kapel_wire::planrebuild::from_journal;
use kapel_word::{InboxItem, InboxKind};
use sha2::{Digest, Sha256};

fn who(role: Role) -> Who {
    Who {
        role,
        session: None,
        env: None,
        model: None,
    }
}

/// Runs `work` on the journal of a stopped core and records the clean stop afterwards, whatever `work` returned.
/// Secret values of the environment and the local config never reach that journal or the stderr log (R-102).
pub fn on_stopped_core(
    journal: &Path,
    socket: &Path,
    work: impl FnOnce(&mut Core) -> Result<String, String>,
) -> Result<String, String> {
    if UnixStream::connect(socket).is_ok() {
        return Err(format!(
            "a core answers on {}: the journal has one writer",
            socket.display()
        ));
    }
    if let Some(folder) = journal.parent() {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    let env = std::env::vars_os().filter_map(|(n, v)| Some((n.into_string().ok()?, v.into_string().ok()?)));
    let config = local_config_text(&|k| std::env::var(k).ok())?;
    let pairs = secrets(env, &config)?;
    kapel_journal::corelog::set_secrets(pairs.clone());
    let mut core = Core::open_with_secrets(journal, pairs).map_err(|e| format!("{}: {e:?}", journal.display()))?;
    let result = work(&mut core);
    let stopped = core
        .record(core_stopped_cleanly())
        .map(drop)
        .map_err(|e| format!("{e:?}"));
    result.and_then(|text| stopped.map(|()| text))
}

/// Registers the project of `project` as a new card; a repeat is an error. A running core is asked to do it.
/// An existing project also gets its known red recorded (R-112) and its old rules sorted (R-114) on a stopped core.
pub fn register(journal: &Path, socket: &Path, project: &Path, kind: ProjectKind) -> Result<String, String> {
    let folder = std::fs::canonicalize(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let text = folder
        .to_str()
        .ok_or_else(|| format!("{}: not a UTF-8 path", folder.display()))?;
    if kind == ProjectKind::Existing {
        check_adoptable(&folder)?;
    }
    let args = serde_json::json!({"folder": text, "kind": kind});
    ask_core(socket, "register_project", &args).unwrap_or_else(|| {
        on_stopped_core(journal, socket, |core| {
            let card = register_in(core, project, kind)?;
            if kind != ProjectKind::Existing {
                return Ok(card);
            }
            let limiter = step_env().map(|env| env.limiter);
            let red = tell_start(core, project, limiter);
            Ok(format!("{card}; {red}; {}", tell_sorting(core, project)))
        })
    })
}

/// Records the template step `step_name` of the project; returns the step done and the next one.
pub fn step(journal: &Path, socket: &Path, project: &Path, step_name: &str, env: &StepEnv) -> Result<String, String> {
    on_stopped_core(journal, socket, |core| {
        let step: Step = serde_json::from_value(step_name.into()).map_err(|_| format!("unknown step {step_name}"))?;
        let (events, mut missing) = (core.events_after(0), Vec::new());
        let mut journal = Vec::new();
        let to = (&mut journal, &mut missing);
        let result = record_step_journaled(project, events, who(Role::Program), step, env, to);
        if !missing.is_empty() {
            let files = load_project_or(project, |name| from_journal(core.events_after(0), name))?;
            record_missing_tools(core, &files.file.name, &missing);
        }
        let event = match result {
            Ok(event) => event,
            Err(refusal) => {
                raise_item(core, project, step).map_err(|e| format!("{refusal}; no inbox item: {e}"))?;
                return Err(refusal);
            }
        };
        let name = event.project.clone();
        for event in journal {
            let seq = core.next_seq().map_err(|e| format!("{e:?}"))?;
            core.append(event_of(event, seq)).map_err(|e| format!("{e:?}"))?;
        }
        record_step_event(core, event)?;
        sort_after_step(core, project, &name, step);
        let next = progress(&name, core.events_after(0)).next();
        Ok(format!(
            "step {} done; next {}",
            step.label(),
            next.map_or("none", Step::label)
        ))
    })
}

/// Makes the next baseline of the changed requirements, with what changed and why; owner-word items are raised when refused.
pub fn rebaseline(journal: &Path, socket: &Path, project: &Path, what: &str, why: &str) -> Result<String, String> {
    on_stopped_core(journal, socket, |core| {
        let event = record_rebaseline(project, core, who(Role::Program), what, why, &step_env()?)?;
        let number = event.data.as_ref().and_then(|data| data["number"].as_u64());
        core.record(event).map_err(|e| format!("{e:?}"))?;
        Ok(format!(
            "baseline {} made",
            number.map_or_else(String::new, |n| n.to_string())
        ))
    })
}

/// Withdraws the open acceptance questions of `step` that ask about another text than the current one.
fn withdraw_stale(core: &mut Core, project_dir: &Path, step: Step) -> Result<(), String> {
    let events = core.events_after(0);
    let Ok(files) = load_project_or(project_dir, |name| from_journal(events, name)) else {
        return Ok(());
    };
    let project = files.file.name;
    let (prefix, current) = match step {
        Step::BaseVersion => {
            let digest = Sha256::digest(&files.requirements);
            ("base-version/", format!("base-version/{digest:x}"))
        }
        // The question is about the last failed text, whatever the file holds now.
        Step::Structure => {
            let last = structureheld::failed_digests(events, &project).first().copied();
            ("structure/", last.map(structure_target).unwrap_or_default())
        }
        _ => return Ok(()),
    };
    let waiting = waiting_from_events(events);
    let stale: Vec<String> = events
        .iter()
        .map(|r| r.event())
        .filter(|event| event.kind == "inbox_item_added")
        .filter_map(|event| {
            let data = |key: &str| event.data.as_ref()?.get(key)?.as_str();
            let (id, subject) = (data("id")?, data("subject")?);
            let open = waiting.iter().any(|w| w.project == project && w.id == id);
            (open && subject.starts_with(prefix) && subject != current).then(|| id.to_string())
        })
        .collect();
    for id in stale {
        record_withdrawal(core, &project, &id, "the text changed").map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

/// Records an inbox item for a refused step that waits for the owner's word, unless one is open on its subject.
pub(crate) fn raise_item(core: &mut Core, project_dir: &Path, step: Step) -> Result<(), String> {
    withdraw_stale(core, project_dir, step)?;
    let events = core.events_after(0);
    if step == Step::BaseVersion
        && let Ok(files) = load_project_or(project_dir, |name| from_journal(events, name))
    {
        let project = files.file.name.as_str();
        let (unasked, said_no) = view_waiting(events, project, &files.requirements);
        if !unasked.is_empty() || !said_no.is_empty() {
            // Out of order nothing is asked yet.
            if progress(project, events).next() != Some(step) {
                return Ok(());
            }
            return raise_waiting(core, project, &files.requirements, &unasked);
        }
        if progress(project, events).next() == Some(step) {
            raise_recovered(core, project_dir)?;
        }
    }
    let events = core.events_after(0);
    let Some((target, title)) = waits_for_word(project_dir, events, step) else {
        return Ok(());
    };
    let files = load_project_or(project_dir, |name| from_journal(events, name))?;
    let project = files.file.name;
    // An answered question is not raised again.
    if step == Step::Structure && structureheld::refused(events, &project, &target) {
        return Ok(());
    }
    let waiting = waiting_from_events(events);
    let open = events.iter().map(|r| r.event()).any(|event| {
        let data = |key: &str| event.data.as_ref()?.get(key)?.as_str();
        event.kind == "inbox_item_added"
            && data("subject") == Some(target.as_str())
            && waiting
                .iter()
                .any(|w| w.project == project && data("id") == Some(w.id.as_str()))
    });
    if open {
        return Ok(());
    }
    let next = events.last().map_or(0, |r| r.event().seq) + 1;
    let id = format!("step/{project}/{next}");
    let item = if step == Step::Stack {
        // Built directly: up to three stacks and the pick are more than a question holds.
        let stack = evidence_file(&files.repo, "stack.toml", toml::from_str::<StackRecord>)?;
        let mut options: Vec<String> = stack.options.into_iter().map(|option| option.name).collect();
        // The one stack of an existing repository is confirmed, not chosen (R-111).
        if options.len() == 1 {
            options = vec!["Yes".into(), "No".into()];
        } else {
            options.push("Pick it yourself".into());
        }
        InboxItem::new(&id, &project, InboxKind::StackChoice, &title, &target).map(|item| InboxItem {
            options,
            recommended: Some(stack.recommended),
            ..item
        })
    } else {
        let options = match step {
            Step::ViewConfirmation => {
                evidence_file(&files.repo, "retelling.toml", toml::from_str::<Retelling>)?.item_options()
            }
            _ => vec!["Yes".into(), "No".into()],
        };
        InboxItem::question(&id, &project, &title, &target, options, 0, None)
    };
    let item = item.map_err(|e| format!("{e:?}"))?;
    record_item(core, &item).map_err(|e| format!("{e:?}"))?;
    if step == Step::ViewConfirmation {
        let shown = retellshown::shown_event(&project, &target, &files.requirements, &files.repo);
        core.record(shown).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

/// Builds the step environment from the local config: claude, the limiter and a review limit of 10 minutes.
fn step_env() -> Result<StepEnv, String> {
    let text = local_config_text(&|k| std::env::var(k).ok())?;
    Ok(StepEnv {
        claude: "claude".into(),
        limiter: parse_limiter(&text).map_err(|e| format!("local config: {e}"))?,
        review_timeout: Duration::from_secs(600),
    })
}

/// Records the step of the command line; the Skeleton step needs the sandbox, which Windows has not.
pub fn run_step(journal: &Path, socket: &Path, project: &Path, step_name: &str) -> Result<String, String> {
    if cfg!(windows) && step_name == "skeleton" {
        return Err("the skeleton step needs the sandbox: not on Windows".into());
    }
    step(journal, socket, project, step_name, &step_env()?)
}

/// Runs `work` on the resolved journal and socket and gives the exit code: the text to stdout, an error to stderr.
pub fn run(
    name: &str,
    paths: Option<(PathBuf, PathBuf)>,
    work: impl FnOnce(&Path, &Path) -> Result<String, String>,
) -> i32 {
    let Some((journal, socket)) = paths else {
        eprintln!("kapel {name}: no home directory; pass --journal and --socket");
        return 2;
    };
    match work(&journal, &socket) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("kapel {name}: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire_steps::tests::Dir;
    use kapel_core::channel::{UnixListener, admit, owner_only};
    use kapel_journal::{Event, read_all};
    use kapel_plan::parse_plan;
    use kapel_runs::local::Limiter;
    use kapel_wire::planjournal::record_plan_file;
    use std::io::{BufRead, Write};
    use std::time::Duration;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn env() -> StepEnv {
        StepEnv {
            claude: "claude".into(),
            limiter: Limiter::default(),
            review_timeout: Duration::from_secs(1),
        }
    }

    fn kinds(journal: &Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        Ok(read_all(journal)?
            .events
            .iter()
            .map(|r| r.event().kind.clone())
            .collect())
    }

    /// The journal holds exactly one raised inbox item, and its subject is the retelling target.
    fn assert_one_item_on_the_target(project: &Path, journal: &Path) -> Outcome {
        let events = read_all(journal)?.events;
        let added: Vec<_> = events.iter().filter(|r| r.event().kind == "inbox_item_added").collect();
        assert_eq!(added.len(), 1);
        let data = added[0].event().data.clone().ok_or("no data")?;
        let text = std::fs::read_to_string(project.join(".kapel/template/retelling.toml"))?;
        assert_eq!(data["subject"], toml::from_str::<Retelling>(&text)?.target());
        Ok(())
    }

    #[test]
    fn register_then_a_repeat_is_refused_and_steps_follow() -> Outcome {
        let dir = Dir::new("cli-register")?;
        let (journal, socket) = (dir.0.join("sub/j.jsonl"), dir.0.join("s.sock"));
        let card = register(&journal, &socket, &dir.0, ProjectKind::New)?;
        assert_eq!(card, "project 1 demo: New, package version 2");
        let repeat = register(&journal, &socket, &dir.0, ProjectKind::New);
        assert_eq!(repeat, Err("demo is already registered".into()));
        let done = step(&journal, &socket, &dir.0, "description", &env())?;
        assert_eq!(done, "step Description done; next Principles");
        Ok(())
    }

    #[test]
    fn a_registered_project_shows_the_default_system() -> Outcome {
        let dir = Dir::new("cli-default-system")?;
        let (journal, socket) = (dir.0.join("d.jsonl"), dir.0.join("s.sock"));
        on_stopped_core(&journal, &socket, |core| {
            crate::firststart::prepare(core).map(|()| String::new())
        })?;
        register(&journal, &socket, &dir.0, ProjectKind::New)?;
        let events = read_all(&journal)?.events;
        let system = kapel_project::projectsystem::current_system("demo", &events);
        assert_eq!(system.as_deref(), Some(kapel_system::shipped::DEFAULT_SYSTEM));
        Ok(())
    }

    #[test]
    fn a_refused_step_journals_only_the_open_and_the_stop() -> Outcome {
        let dir = Dir::new("cli-refused")?;
        let socket = dir.0.join("s.sock");
        for (name, why) in [("bogus", "unknown step"), ("plan", "refused")] {
            let journal = dir.0.join(format!("{name}.jsonl"));
            let error = step(&journal, &socket, &dir.0, name, &env()).err().unwrap_or_default();
            assert!(error.contains(why), "{error}");
            assert_eq!(kinds(&journal)?, ["core_started", "core_stopped"]);
        }
        Ok(())
    }

    #[test]
    fn a_view_step_without_the_word_raises_one_item_and_not_a_second() -> Outcome {
        let dir = Dir::new("cli-word")?;
        let (journal, socket) = (dir.0.join("w.jsonl"), dir.0.join("s.sock"));
        register(&journal, &socket, &dir.0, ProjectKind::New)?;
        for name in ["description", "principles", "requirements"] {
            step(&journal, &socket, &dir.0, name, &env())?;
        }
        for _ in 0..2 {
            let refused = step(&journal, &socket, &dir.0, "view_confirmation", &env());
            assert!(refused.is_err_and(|e| e.contains("refused")));
        }
        assert_one_item_on_the_target(&dir.0, &journal)
    }

    #[test]
    fn without_the_plan_file_a_refused_view_step_raises_its_item_from_the_journal_plan() -> Outcome {
        let dir = Dir::new("cli-word-rebuilt")?;
        let (journal, socket) = (dir.0.join("w.jsonl"), dir.0.join("s.sock"));
        register(&journal, &socket, &dir.0, ProjectKind::New)?;
        let text = std::fs::read_to_string(dir.0.join("plan.toml"))?;
        let plan = parse_plan(&text).map_err(|e| format!("{e:?}"))?;
        on_stopped_core(&journal, &socket, |core| {
            record_plan_file(core, "demo", &plan).map_err(|e| format!("{e:?}"))?;
            Ok(String::new())
        })?;
        std::fs::remove_file(dir.0.join("plan.toml"))?;
        for name in ["description", "principles", "requirements"] {
            step(&journal, &socket, &dir.0, name, &env())?;
        }
        let refused = step(&journal, &socket, &dir.0, "view_confirmation", &env());
        assert!(refused.is_err_and(|e| e.contains("refused") && !e.contains("no inbox item")));
        assert_one_item_on_the_target(&dir.0, &journal)
    }

    #[test]
    fn a_view_step_refused_for_a_missing_earlier_step_raises_no_item() -> Outcome {
        let dir = Dir::new("cli-early")?;
        let (journal, socket) = (dir.0.join("w.jsonl"), dir.0.join("s.sock"));
        register(&journal, &socket, &dir.0, ProjectKind::New)?;
        let refused = step(&journal, &socket, &dir.0, "view_confirmation", &env());
        assert!(refused.is_err_and(|e| e.contains("refused")));
        assert!(!kinds(&journal)?.iter().any(|kind| kind == "inbox_item_added"));
        Ok(())
    }

    #[test]
    fn after_a_change_only_the_item_of_the_current_text_stays_open() -> Outcome {
        let dir = Dir::new("cli-stale")?;
        let (journal, socket) = (dir.0.join("w.jsonl"), dir.0.join("s.sock"));
        let digest = |name: &str| std::fs::read(dir.0.join(name)).map(|text| format!("{:x}", Sha256::digest(text)));
        let base = format!("base-version/{}", digest("requirements.md")?);
        let structure = format!("structure/{}", digest(".kapel/template/structure.toml")?);
        let items = [
            ("a", "demo", "base-version/old"),
            ("b", "demo", base.as_str()),
            ("c", "demo", "structure/old"),
            ("d", "demo", structure.as_str()),
            ("e", "other", "base-version/old"),
        ];
        on_stopped_core(&journal, &socket, |core| {
            let failed = Event {
                kind: crate::basereviewrounds::STRUCTURE_FAILED.into(),
                data: Some(serde_json::json!({ "structure_sha256": structure.trim_start_matches("structure/") })),
                ..kapel_project::steplog::step_event("demo", Step::Structure, who(Role::Program))
            };
            core.record(failed).map_err(|e| format!("{e:?}"))?;
            for (id, project, subject) in items {
                let options = vec!["Yes".into(), "No".into()];
                let item = InboxItem::question(id, project, "accept it as it is?", subject, options, 0, None)
                    .map_err(|e| format!("{e:?}"))?;
                record_item(core, &item).map_err(|e| format!("{e:?}"))?;
            }
            raise_item(core, &dir.0, Step::BaseVersion)?;
            raise_item(core, &dir.0, Step::Structure)?;
            let open = waiting_from_events(core.events_after(0));
            Ok(open.into_iter().map(|item| item.id).collect())
        })
        .map(|open| assert_eq!(open, "bde"))?;
        Ok(())
    }

    #[test]
    fn a_running_core_is_asked_to_register_and_a_step_is_refused() -> Outcome {
        let dir = Dir::new("cli-running")?;
        let (journal, socket) = (dir.0.join("j.jsonl"), dir.0.join("s.sock"));
        let listener = UnixListener::bind(&socket)?;
        owner_only(&socket)?;
        let path = socket.clone();
        // The first connection is the probe of ask_core; the second carries the hello line and the command.
        let core = std::thread::spawn(move || -> std::io::Result<(String, UnixListener)> {
            let mut probe = listener.accept()?.0;
            // The probe sends nothing more, so only its key is taken before it is dropped.
            let _ = admit(&mut probe, &path);
            drop(probe);
            let mut stream = listener.accept()?.0;
            admit(&mut stream, &path)?;
            let mut lines = std::io::BufReader::new(stream.try_clone()?).lines();
            lines.next().transpose()?;
            let command = lines.next().transpose()?.unwrap_or_default();
            writeln!(
                stream,
                "{{\"type\":\"hello\",\"version\":1}}\n{{\"type\":\"ack\",\"seq\":1}}"
            )?;
            Ok((command, listener))
        });
        let answer = register(&journal, &socket, &dir.0, ProjectKind::New);
        assert_eq!(answer, Ok("sent to the running core, which records it".into()));
        let (command, _listener) = core.join().map_err(|_| "listener panicked")??;
        let sent: serde_json::Value = serde_json::from_str(&command)?;
        let folder = std::fs::canonicalize(&dir.0)?;
        assert_eq!(sent["command"], "register_project");
        assert_eq!(sent["args"]["folder"], folder.to_str().unwrap_or_default());
        assert_eq!(sent["args"]["kind"], "new");
        let refused = step(&journal, &socket, &dir.0, "description", &env());
        assert!(refused.is_err_and(|e| e.contains("a core answers")));
        assert!(!journal.exists());
        Ok(())
    }
}
