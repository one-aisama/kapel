//! The owner's continuation of a closed session, validated for the live host (R-004).

use crate::backend::registered;
use crate::live::Live;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::Done;
use kapel_project::archive::archived;
use kapel_sessions::Registry;

fn refused(why: String) -> Refusal {
    Refusal::Refused(why)
}

/// Continues the closed session `number` with the owner's message.
pub fn resume(core: &mut Core, live: &mut impl Live, number: &str, message: &str) -> Result<Done, Refusal> {
    if message.trim().is_empty() {
        return Err(refused("message must not be blank".to_string()));
    }
    let registry = Registry::from_events(core.events_after(0));
    let entry = registry.get(number);
    let entry = entry.ok_or_else(|| refused(format!("no session {number}")))?;
    if !entry.state.is_some_and(|state| state.is_terminal()) {
        return Err(refused(format!("session {number} is still open")));
    }
    let project = &entry.project;
    if !registered(core.events_after(0), project) {
        return Err(refused(format!("no project {project}")));
    }
    if archived(project, core.events_after(0)) {
        return Err(refused(format!("project {project} is archived")));
    }
    let seq = live.continue_session(core, project, entry.record.clone(), message)?;
    Ok(Done { seq: Some(seq) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use kapel_core::pages::Pages;
    use kapel_link::Action;
    use kapel_sessions::SessionRecord;
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Keeps what the hook was handed.
    #[derive(Default)]
    struct Host(Vec<(String, String, String)>);

    impl Live for Host {
        fn continue_session(&mut self, _: &mut Core, project: &str, c: SessionRecord, m: &str) -> Result<u64, Refusal> {
            self.0.push((project.into(), c.number, m.into()));
            Ok(42)
        }
    }

    fn put(core: &mut Core, kind: &str, project: &str, session: Option<&str>, data: Value) -> R {
        let who = json!({"role": "owner", "session": session});
        let event = json!({"seq": 0, "kind": kind, "project": project, "who": who, "data": data});
        Ok(core.record(serde_json::from_value(event)?).map(drop)?)
    }

    fn act(core: &mut Core, backend: &mut Backend<Host>, number: &str, message: &str) -> Result<Done, Refusal> {
        let (number, message) = (number.to_string(), message.to_string());
        backend.act(core, &Action::ContinueSession { number, message })
    }

    #[test]
    fn a_closed_session_reaches_the_hook_and_each_refusal_reaches_none() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-sessionactions-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let package = json!({"version": 1, "elements": [], "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": package});
        put(&mut core, "project_registered", "p", None, data)?;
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
        let bad = [("1", " "), ("2", "on"), ("3", "on"), ("9", "on")];
        let mut refusals: Vec<_> = bad.map(|(n, m)| act(&mut core, &mut backend, n, m)).into();
        put(&mut core, "project_archived", "p", None, json!({}))?;
        refusals.push(act(&mut core, &mut backend, "1", "on"));
        for refusal in refusals {
            assert!(matches!(refusal, Err(Refusal::Refused(_))), "{refusal:?}");
        }
        assert_eq!(backend.live.0.len(), 1);
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
