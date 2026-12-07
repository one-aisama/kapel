//! The owner's new session, continuation of a closed one and message, interrupt and close of a session, validated for the live host (R-004, R-125).

use crate::backend::{ready, registered};
use crate::live::{Job, Live, SessionEnd};
use kapel_core::core::Core;
use kapel_core::pages::{ActLater, Refusal};
use kapel_journal::{Event, Recorded};
use kapel_link::Done;
use kapel_model::Role;
use kapel_project::archive::archived;
use kapel_sessions::{Effort, Permissions, Registry, SessionRecord, created_event};
use serde_json::{Value, json};

fn refused(why: String) -> Refusal {
    Refusal::Refused(why)
}

/// A project that can have sessions: registered and not archived.
fn open_project(events: &[Recorded], project: &str) -> Result<(), Refusal> {
    if !registered(events, project) {
        return Err(refused(format!("no project {project}")));
    }
    if archived(project, events) {
        return Err(refused(format!("project {project} is archived")));
    }
    Ok(())
}

fn not_blank(field: &str, text: &str) -> Result<String, Refusal> {
    if text.trim().is_empty() {
        return Err(refused(format!("{field} must not be blank")));
    }
    Ok(text.to_string())
}

/// The value whose serde name is `text`.
fn named<T: serde::de::DeserializeOwned>(field: &str, text: &str) -> Result<T, Refusal> {
    serde_json::from_value(Value::from(text)).map_err(|_| refused(format!("unknown {field} {text}")))
}

/// The texts of the owner's new session action.
#[derive(Debug, Clone, Copy)]
pub struct Texts<'a> {
    pub project: &'a str,
    pub device: &'a str,
    pub folder: &'a str,
    pub role: &'a str,
    pub model: &'a str,
    pub effort: &'a str,
    pub permissions: &'a str,
    pub message: &'a str,
}

/// The checked parameters of a new session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parameters {
    pub device: String,
    pub folder: String,
    pub role: Role,
    pub model: String,
    pub effort: Effort,
    pub permissions: Permissions,
}

/// Checks the texts of a new session against the journal.
pub fn check(events: &[Recorded], texts: Texts<'_>) -> Result<Parameters, Refusal> {
    not_blank("message", texts.message)?;
    let role = named("role", texts.role)?;
    if !matches!(role, Role::Center | Role::Executor | Role::Reviewer) {
        return Err(refused(format!("no session has the role {}", texts.role)));
    }
    let parameters = Parameters {
        device: not_blank("device", texts.device)?,
        folder: not_blank("folder", texts.folder)?,
        role,
        model: not_blank("model", texts.model)?,
        effort: named("effort", texts.effort)?,
        permissions: named("permissions", texts.permissions)?,
    };
    open_project(events, texts.project)?;
    Ok(parameters)
}

/// Starts a new session with the owner's parameters and message.
pub fn start(core: &mut Core, live: &mut impl Live, texts: Texts<'_>) -> Result<Done, Refusal> {
    let parameters = check(core.events_after(0), texts)?;
    let seq = live.start_session(core, texts.project, parameters, texts.message)?;
    Ok(done(seq))
}

fn done(seq: u64) -> Done {
    Done { seq: Some(seq) }
}

/// The slow action that runs the job of the hook, then its end.
fn deferred(job: Job<SessionEnd>) -> ActLater {
    Box::new(move || {
        let end = job();
        Box::new(move |core: &mut Core| end(core).map(done))
    })
}

/// As `start`, but a job of the hook runs later.
pub fn start_later(core: &mut Core, live: &mut impl Live, texts: Texts<'_>) -> ActLater {
    let parameters = match check(core.events_after(0), texts) {
        Ok(parameters) => parameters,
        Err(refusal) => return ready(Err(refusal)),
    };
    match live.session_job(core.events_after(0), texts.project, &parameters, texts.message) {
        Some(job) => deferred(job),
        None => ready(
            live.start_session(core, texts.project, parameters, texts.message)
                .map(done),
        ),
    }
}

/// Continues the closed session `number` with the owner's message.
pub fn resume(core: &mut Core, live: &mut impl Live, number: &str, message: &str) -> Result<Done, Refusal> {
    let (project, closed) = continuable(core, number, message)?;
    let seq = live.continue_session(core, &project, closed, message)?;
    Ok(done(seq))
}

/// As `resume`, but a job of the hook runs later.
pub fn resume_later(core: &mut Core, live: &mut impl Live, number: &str, message: &str) -> ActLater {
    let (project, closed) = match continuable(core, number, message) {
        Ok(found) => found,
        Err(refusal) => return ready(Err(refusal)),
    };
    match live.continuation_job(core.events_after(0), &project, &closed, message) {
        Some(job) => deferred(job),
        None => ready(live.continue_session(core, &project, closed, message).map(done)),
    }
}

/// The project and record of the session `number`, if the owner may continue it with `message`.
fn continuable(core: &Core, number: &str, message: &str) -> Result<(String, SessionRecord), Refusal> {
    not_blank("message", message)?;
    let registry = Registry::from_events(core.events_after(0));
    let entry = registry.get(number);
    let entry = entry.ok_or_else(|| refused(format!("no session {number}")))?;
    if !entry.state.is_some_and(|state| state.is_terminal()) {
        return Err(refused(format!("session {number} is still open")));
    }
    open_project(core.events_after(0), &entry.project)?;
    Ok((entry.project.clone(), entry.record.clone()))
}

/// Hands the owner's message to the session `session`; the journal keeps its length, never its text.
pub fn say(core: &mut Core, live: &mut impl Live, session: &str, text: &str) -> Result<Done, Refusal> {
    not_blank("text", text)?;
    deliver(core, live, session, text, json!({"chars": text.chars().count()}))
}

/// Hands the owner's slash command to the session `session`; the journal keeps its name and length, never its argument.
pub fn command(
    core: &mut Core,
    live: &mut impl Live,
    session: &str,
    command: &str,
    args: &[String],
) -> Result<Done, Refusal> {
    let name = command.trim_start_matches('/');
    let wanted = match name {
        "compact" | "context" | "usage" => 0,
        "model" => 1,
        _ => return Err(refused(format!("unknown command {command}"))),
    };
    if args.len() != wanted || args.iter().any(|arg| arg.trim().is_empty()) {
        return Err(refused(format!("command {name} takes {wanted} argument(s)")));
    }
    let text = std::iter::once(format!("/{name}"))
        .chain(args.iter().cloned())
        .collect::<Vec<_>>()
        .join(" ");
    deliver(
        core,
        live,
        session,
        &text,
        json!({"chars": text.chars().count(), "command": name}),
    )
}

/// Refuses a session the journal does not know or holds as closed.
fn still_open(events: &[Recorded], session: &str) -> Result<(), Refusal> {
    let registry = Registry::from_events(events);
    let entry = registry.get(session);
    let entry = entry.ok_or_else(|| refused(format!("no session {session}")))?;
    if entry.state.is_some_and(|state| state.is_terminal()) {
        return Err(refused(format!("session {session} is already closed")));
    }
    Ok(())
}

/// Interrupts the running turn of the session `session`.
pub fn interrupt(core: &Core, live: &mut impl Live, session: &str) -> Result<Done, Refusal> {
    still_open(core.events_after(0), session)?;
    live.interrupt(session)?;
    Ok(Done { seq: None })
}

/// Journals the end of the session `session` and has the live host close it; a unit's session is not closed so.
pub fn close(core: &mut Core, live: &mut impl Live, session: &str) -> Result<Done, Refusal> {
    still_open(core.events_after(0), session)?;
    let events = core.events_after(0);
    let unit = (events.iter().map(Recorded::event))
        .filter(|e| e.kind == "session_created" && e.who.session.as_deref() == Some(session))
        .find_map(|e| e.unit.as_deref());
    if let Some(unit) = unit {
        let why = format!("session {session} works on unit {unit}: withdraw the unit instead");
        return Err(refused(why));
    }
    let registry = Registry::from_events(events);
    let entry = registry.get(session);
    let entry = entry.ok_or_else(|| refused(format!("no session {session}")))?;
    let mut end = created_event(&entry.record, &entry.project);
    end.kind = match entry.state {
        Some(_) => "session_dropped".into(),
        None => "session_start_rejected".into(),
    };
    end.who.role = Role::Program;
    end.who.model = None;
    end.data = json!({"reason": "owner_closed", "session": session, "device": entry.record.device});
    let recorded = core.record(end.into_event(0));
    let seq = recorded.map_err(|e| Refusal::Unavailable(e.to_string()))?.event().seq;
    live.close_sessions(&[session.to_string()]);
    Ok(done(seq))
}

/// Hands `text` to the session and journals `data` as the owner's message.
fn deliver(core: &mut Core, live: &mut impl Live, session: &str, text: &str, data: Value) -> Result<Done, Refusal> {
    let registry = Registry::from_events(core.events_after(0));
    let entry = registry.get(session);
    let entry = entry.ok_or_else(|| refused(format!("no session {session}")))?;
    open_project(core.events_after(0), &entry.project)?;
    live.say(session, text)?;
    let who = json!({"role": "owner", "session": session});
    let event = json!({"seq": 0, "kind": "owner_message", "project": entry.project, "who": who, "data": data});
    let event: Event = serde_json::from_value(event).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let recorded = core.record(event).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let seq = Some(recorded.event().seq);
    Ok(Done { seq })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::pages::Pages;
    use kapel_link::Action;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Keeps what the hook was handed.
    #[derive(Default)]
    struct Host(
        Vec<(String, String, String)>,
        Vec<(String, Parameters, String)>,
        Vec<(String, String)>,
    );

    impl Live for Host {
        fn say(&mut self, session: &str, text: &str) -> Result<(), Refusal> {
            self.2.push((session.into(), text.into()));
            Ok(())
        }

        fn continue_session(&mut self, _: &mut Core, project: &str, c: SessionRecord, m: &str) -> Result<u64, Refusal> {
            self.0.push((project.into(), c.number, m.into()));
            Ok(42)
        }

        fn start_session(&mut self, _: &mut Core, project: &str, p: Parameters, m: &str) -> Result<u64, Refusal> {
            self.1.push((project.into(), p, m.into()));
            Ok(43)
        }
    }

    fn put(core: &mut Core, kind: &str, project: &str, session: Option<&str>, data: Value) -> R {
        let who = json!({"role": "owner", "session": session});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "data": data});
        Ok(core.record(serde_json::from_value(event)?).map(drop)?)
    }

    /// Offers only job forms; the end of a job answers 7 plus the number of jobs asked so far.
    #[derive(Default)]
    struct Slow(u64);

    impl Slow {
        fn job(&mut self) -> Option<Job<SessionEnd>> {
            self.0 += 1;
            let seq = 7 + self.0;
            Some(Box::new(move || Box::new(move |_: &mut Core| Ok(seq))))
        }
    }

    impl Live for Slow {
        fn session_job(&mut self, _: &[Recorded], _: &str, _: &Parameters, _: &str) -> Option<Job<SessionEnd>> {
            self.job()
        }

        fn continuation_job(&mut self, _: &[Recorded], _: &str, _: &SessionRecord, _: &str) -> Option<Job<SessionEnd>> {
            self.job()
        }
    }

    /// Runs the slow action as the server does: first its job, then its end.
    fn later<L: Live>(core: &mut Core, backend: &mut Backend<L>, action: &Action) -> Result<Done, Refusal> {
        let slow = backend.act_later(core, action);
        slow.ok_or_else(|| Refusal::Unavailable("no slow action".into()))?()(core)
    }

    fn act(core: &mut Core, backend: &mut Backend<Host>, number: &str, message: &str) -> Result<Done, Refusal> {
        let (number, message) = (number.to_string(), message.to_string());
        backend.act(core, &Action::ContinueSession { number, message })
    }

    /// A fresh journal that holds the registered project `p`.
    fn core_with_project(test: &str) -> Result<(std::path::PathBuf, Core), Box<dyn std::error::Error>> {
        let dir = std::env::temp_dir().join(format!("kapel-pages-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        put(&mut core, "project_registered", "p", None, data)?;
        Ok((dir, core))
    }

    #[test]
    fn new_session_parameters_are_accepted_or_refused() -> R {
        let (dir, mut core) = core_with_project("newsession")?;
        let good = Texts {
            project: "p",
            device: "d",
            folder: "f",
            role: "executor",
            model: "m",
            effort: "low",
            permissions: "accept_edits",
            message: "go",
        };
        let expected = Parameters {
            device: "d".into(),
            folder: "f".into(),
            role: Role::Executor,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::AcceptEdits,
        };
        assert_eq!(check(core.events_after(0), good), Ok(expected));
        for (role, effort, permissions) in [("center", "medium", "default"), ("reviewer", "max", "bypass")] {
            let texts = Texts {
                role,
                effort,
                permissions,
                ..good
            };
            assert!(check(core.events_after(0), texts).is_ok(), "{texts:?}");
        }
        let bad = [
            Texts { device: " ", ..good },
            Texts { folder: "", ..good },
            Texts { model: " ", ..good },
            Texts { message: "\n", ..good },
            Texts { role: "owner", ..good },
            Texts {
                role: "program",
                ..good
            },
            Texts { role: "boss", ..good },
            Texts { effort: "Low", ..good },
            Texts {
                permissions: "acceptEdits",
                ..good
            },
            Texts {
                project: "unknown",
                ..good
            },
        ];
        for texts in bad {
            let refusal = check(core.events_after(0), texts);
            assert!(matches!(refusal, Err(Refusal::Refused(_))), "{texts:?}");
        }
        put(&mut core, "project_archived", "p", None, json!({}))?;
        assert!(matches!(check(core.events_after(0), good), Err(Refusal::Refused(_))));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_closed_session_reaches_the_hook_and_each_refusal_reaches_none() -> R {
        let (dir, mut core) = core_with_project("sessionactions")?;
        for (number, project) in [("1", "p"), ("2", "p"), ("3", "unknown")] {
            let record = json!({
                "number": number, "device": "d", "folder": "f", "role": "executor", "model": "m",
                "effort": "low", "permissions": "plan", "variant": "executor",
                "system": {"name": "web", "package_version": "1"}, "resumes": null,
            });
            put(&mut core, "session_created", project, Some(number), record)?;
            put(&mut core, "session_init", project, Some(number), json!({}))?;
        }
        for (number, project) in [("1", "p"), ("3", "unknown")] {
            put(&mut core, "session_dropped", project, Some(number), json!({}))?;
        }
        let mut backend = Backend::new(Host::default());
        assert_eq!(act(&mut core, &mut backend, "1", "on"), Ok(Done { seq: Some(42) }));
        assert_eq!(backend.live.0, [("p".into(), "1".into(), "on".into())]);
        let on = |message: &str| Action::ContinueSession {
            number: "1".into(),
            message: message.into(),
        };
        assert_eq!(later(&mut core, &mut backend, &on("on")), Ok(Done { seq: Some(42) }));
        let mut slow = Backend::new(Slow::default());
        assert_eq!(later(&mut core, &mut slow, &on("on")), Ok(Done { seq: Some(8) }));
        let refused = later(&mut core, &mut slow, &on(" "));
        assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        assert_eq!(slow.live.0, 1);
        let bad = [("1", " "), ("2", "on"), ("3", "on"), ("9", "on")];
        let mut refusals: Vec<_> = bad.map(|(n, m)| act(&mut core, &mut backend, n, m)).into();
        put(&mut core, "project_archived", "p", None, json!({}))?;
        refusals.push(act(&mut core, &mut backend, "1", "on"));
        for refusal in refusals {
            assert!(matches!(refusal, Err(Refusal::Refused(_))), "{refusal:?}");
        }
        assert_eq!(backend.live.0.len(), 2);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_new_session_reaches_the_hook_and_a_refused_one_does_not() -> R {
        let (dir, mut core) = core_with_project("startsession")?;
        let new = |device: &str| Action::NewSession {
            project: "p".into(),
            device: device.into(),
            folder: "f".into(),
            role: "reviewer".into(),
            model: "m".into(),
            effort: "max".into(),
            permissions: "plan".into(),
            message: "go".into(),
        };
        let mut backend = Backend::new(Host::default());
        assert_eq!(backend.act(&mut core, &new("d")), Ok(Done { seq: Some(43) }));
        let expected = Parameters {
            device: "d".into(),
            folder: "f".into(),
            role: Role::Reviewer,
            model: "m".into(),
            effort: Effort::Max,
            permissions: Permissions::Plan,
        };
        assert_eq!(backend.live.1, [("p".into(), expected, "go".into())]);
        let refused = backend.act(&mut core, &new(" "));
        assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        assert_eq!(backend.live.1.len(), 1);
        assert_eq!(later(&mut core, &mut backend, &new("d")), Ok(Done { seq: Some(43) }));
        let mut slow = Backend::new(Slow::default());
        assert_eq!(later(&mut core, &mut slow, &new("d")), Ok(Done { seq: Some(8) }));
        let refused = later(&mut core, &mut slow, &new(" "));
        assert!(matches!(refused, Err(Refusal::Refused(_))), "{refused:?}");
        assert_eq!(slow.live.0, 1);
        let unserved = Backend::new(NoLive).act(&mut core, &new("d"));
        assert!(matches!(unserved, Err(Refusal::Unavailable(_))), "{unserved:?}");
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_message_reaches_the_hook_and_only_its_length_is_recorded() -> R {
        let (dir, mut core) = core_with_project("saysession")?;
        let record = json!({
            "number": "1", "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "plan", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "resumes": null,
        });
        put(&mut core, "session_created", "p", Some("1"), record)?;
        let send = |session: &str, text: &str| Action::SendMessage {
            session: session.into(),
            text: text.into(),
        };
        let mut backend = Backend::new(Host::default());
        let done = backend.act(&mut core, &send("1", "secret words"));
        assert_eq!(backend.live.2, [("1".into(), "secret words".into())]);
        let last = core.events_after(0).last().ok_or("no event")?.event();
        assert_eq!(done, Ok(Done { seq: Some(last.seq) }));
        let kept = serde_json::to_value(last)?;
        assert_eq!(kept["kind"], "owner_message");
        assert_eq!(kept["project"], "p");
        assert_eq!(kept["who"], json!({"role": "owner", "session": "1"}));
        assert_eq!(kept["data"], json!({"chars": 12}));
        let count = core.events_after(0).len();
        for (session, text) in [("1", " \n"), ("9", "on")] {
            let refusal = backend.act(&mut core, &send(session, text));
            assert!(matches!(refusal, Err(Refusal::Refused(_))), "{refusal:?}");
        }
        assert_eq!(backend.live.2.len(), 1);
        let unserved = Backend::new(NoLive).act(&mut core, &send("1", "on"));
        assert_eq!(unserved, Err(Refusal::Unavailable("no live session host".into())));
        assert_eq!(core.events_after(0).len(), count);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    #[test]
    fn a_command_reaches_the_hook_and_its_argument_is_not_recorded() -> R {
        let (dir, mut core) = core_with_project("sessioncommand")?;
        let record = json!({
            "number": "1", "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "plan", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "resumes": null,
        });
        put(&mut core, "session_created", "p", Some("1"), record)?;
        let run = |session: &str, command: &str, args: &[&str]| Action::SessionCommand {
            session: session.into(),
            command: command.into(),
            args: args.iter().map(|arg| arg.to_string()).collect(),
        };
        let mut backend = Backend::new(Host::default());
        assert!(backend.act(&mut core, &run("1", "usage", &[])).is_ok());
        assert!(backend.act(&mut core, &run("1", "/compact", &[])).is_ok());
        assert!(backend.act(&mut core, &run("1", "model", &["topsecret"])).is_ok());
        let said = [("1", "/usage"), ("1", "/compact"), ("1", "/model topsecret")];
        assert_eq!(backend.live.2, said.map(|(s, t)| (s.to_string(), t.to_string())));
        let last = core.events_after(0).last().ok_or("no event")?.event();
        let kept = serde_json::to_value(last)?;
        assert_eq!(kept["kind"], "owner_message");
        assert_eq!(kept["data"], json!({"chars": 16, "command": "model"}));
        let count = core.events_after(0).len();
        let bad = [
            ("1", "clear", vec![]),
            ("1", "usage", vec!["x"]),
            ("1", "model", vec![]),
            ("1", "model", vec!["a", "b"]),
            ("9", "usage", vec![]),
        ];
        for (session, name, args) in bad {
            let refusal = backend.act(&mut core, &run(session, name, &args));
            assert!(matches!(refusal, Err(Refusal::Refused(_))), "{refusal:?}");
        }
        assert_eq!(backend.live.2.len(), 3);
        assert_eq!(core.events_after(0).len(), count);
        assert!(!std::fs::read_to_string(dir.join("j.jsonl"))?.contains("topsecret"));
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }

    /// Keeps the sessions the hook was told to interrupt and to close.
    #[derive(Default)]
    struct Stops(Vec<String>, Vec<String>);

    impl Live for Stops {
        fn interrupt(&mut self, session: &str) -> Result<(), Refusal> {
            self.0.push(session.into());
            Ok(())
        }

        fn close_sessions(&mut self, numbers: &[String]) {
            self.1.extend_from_slice(numbers);
        }
    }

    #[test]
    fn only_an_open_session_is_interrupted_or_closed() -> R {
        let (dir, mut core) = core_with_project("stopsession")?;
        for number in ["1", "2", "3", "4"] {
            let record = json!({
                "number": number, "device": "d", "folder": "f", "role": "executor", "model": "m",
                "effort": "low", "permissions": "plan", "variant": "executor",
                "system": {"name": "web", "package_version": "1"}, "resumes": null,
            });
            let who = json!({"role": "executor", "session": number});
            let mut created = json!({"seq": 0, "kind": "session_created", "project": "p", "who": who, "data": record});
            if number == "3" {
                created["unit"] = "U-1".into();
            }
            core.record(serde_json::from_value(created)?)?;
            if number != "4" {
                put(&mut core, "session_init", "p", Some(number), json!({}))?;
            }
        }
        put(&mut core, "session_dropped", "p", Some("2"), json!({}))?;
        let interrupt = |session: &str| Action::InterruptSession {
            session: session.into(),
        };
        let close = |session: &str| Action::CloseSession {
            session: session.into(),
        };
        let mut backend = Backend::new(Stops::default());
        assert_eq!(backend.act(&mut core, &interrupt("1")), Ok(Done { seq: None }));
        for number in ["1", "4"] {
            let closed = backend.act(&mut core, &close(number));
            assert!(matches!(closed, Ok(Done { seq: Some(_) })), "{closed:?}");
            let registry = Registry::from_events(core.events_after(0));
            let state = registry.get(number).and_then(|entry| entry.state);
            assert!(state.is_some_and(|state| state.is_terminal()), "{state:?}");
        }
        for action in [
            close("1"),
            close("3"),
            close("4"),
            interrupt("2"),
            close("2"),
            interrupt("9"),
            close("9"),
        ] {
            let refusal = backend.act(&mut core, &action);
            assert!(matches!(refusal, Err(Refusal::Refused(_))), "{refusal:?}");
        }
        assert_eq!(backend.live.0, ["1"]);
        assert_eq!(backend.live.1, ["1", "4"]);
        let unserved = Backend::new(NoLive).act(&mut core, &interrupt("3"));
        assert!(matches!(unserved, Err(Refusal::Unavailable(_))), "{unserved:?}");
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
