//! A note of a session's rule is journaled as an event of that session (R-006, R-015, R-093).

use kapel_core::core::Core;
use kapel_sessions::{Note, OwnerReply, created_event};

use crate::host::Host;
use crate::sessiontask::Tag;

/// Answers the question the session waits on with a denial that says `why`. A session that has ended, or whose oldest
/// open request is no question, is left alone. The feed records `permission_answered` when the host reports it.
pub(crate) fn deny_question(host: &Host, session: &str, why: String) {
    if host.asks(session).is_empty() {
        return;
    }
    if let Err(error) = host.answer(session, OwnerReply::Deny(why)) {
        eprintln!("kapel: the question of session {session} is not answered: {error}");
    }
}

/// Records one note; a failed write is only printed, the fault stays set in the core.
pub(crate) fn journal(core: &mut Core, tag: &Tag, project: &str, note: Note) {
    let mut new = created_event(&tag.record, project);
    new.kind = note.kind;
    new.data = note.data;
    if let Some(data) = new.data.as_object_mut() {
        data.insert("session".into(), tag.record.number.clone().into());
    }
    let mut event = new.into_event(0);
    event.unit = (!tag.unit.is_empty()).then(|| tag.unit.clone());
    if let Err(error) = core.record(event) {
        eprintln!("kapel: an event is not recorded: {error}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::drive::Feed;
    use crate::feed::{FeedParts, LocalFeed};
    use crate::host::Host;
    use crate::testdir::TestDir;
    use kapel_model::Role;
    use kapel_sessions::{Asker, SessionExtras, session_rule_with};
    use serde_json::json;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const ASKING: &str = r#"while read -r line; do case "$line" in *'"type":"user"'*)
        echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Unknown","input":{}}}'
        echo '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"done"}'
    ;; esac; done"#;

    const PROJECT: &str = r#"
        name = "demo"
        plan = "plan.toml"
        requirements = "requirements.md"
        main_branch = "main"
        units_folder = "units"
        required_systems = ["linux"]
        env_version = "1"
        roles.executor = { model = "model-a", effort = "medium" }
        roles.reviewer = { model = "model-b", effort = "high" }
    "#;

    #[test]
    fn a_request_under_no_rule_reaches_the_journal() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("sessionnotes", "norule")?;
        let host = Arc::new(Host::new()?);
        let mut feed = LocalFeed::new(FeedParts {
            repo: dir.to_path_buf(),
            units: dir.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|error| format!("{error:?}"))?,
            host: host.clone(),
            limiter: toml::from_str("")?,
            assumed: None,
        });
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        // The first call recovers a restart: it comes before any session of this run exists.
        feed.signals(&mut core);
        let mut launching = crate::sessiontask::tests::launching("sh")?;
        launching.args = vec!["-c".into(), ASKING.into()];
        // A center with no desk: the end of its turn starts no second turn.
        launching.tag.record.role = Role::Center;
        let extras = SessionExtras::default();
        launching.notes = extras.notes.clone();
        launching.rule = session_rule_with(Vec::new(), Asker::Center, None, crate::localos::local_os(), extras);
        host.launch(launching)?;
        let ended = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "session_result");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ended(&core) && Instant::now() < deadline {
            feed.signals(&mut core);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ended(&core));
        let events = core.events_after(0).iter().map(|recorded| recorded.event());
        let noted: Vec<_> = events.filter(|event| event.kind == "permission_no_rule").collect();
        assert_eq!(noted.len(), 1);
        assert_eq!(noted[0].who.role, Role::Center);
        assert_eq!(noted[0].who.session.as_deref(), Some("7"));
        assert_eq!(noted[0].unit.as_deref(), Some("U-001"));
        assert_eq!(noted[0].device.as_deref(), Some("device-a"));
        assert_eq!(noted[0].data, Some(json!({"tool": "Unknown", "session": "7"})));
        Ok(())
    }
}
