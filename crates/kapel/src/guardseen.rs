//! A denial by a session's rule is journaled as a guard trigger of that session (R-105, R-098).

use kapel_core::core::Core;
use kapel_metrics::kind::GUARD_TRIGGER;
use kapel_sessions::created_event;
use serde_json::json;

use crate::sessiontask::Tag;

/// Records one trigger; a failed write is only printed, the fault stays set in the core.
pub(crate) fn denied(core: &mut Core, tag: &Tag, project: &str, reason: &str) {
    let mut new = created_event(&tag.record, project);
    new.kind = GUARD_TRIGGER.into();
    new.data = json!({"reason": reason});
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
    use kapel_claude::session::Answer;
    use kapel_model::Role;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const ASKING: &str = r#"while read -r line; do case "$line" in *'"type":"user"'*)
        echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{}}}'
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
    fn a_denying_rule_gives_one_trigger_and_an_allowing_rule_none() -> Result<(), Box<dyn std::error::Error>> {
        let dir = TestDir::new("guardseen", "rules")?;
        for deny in [true, false] {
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
            let mut core = Core::open(&dir.join(format!("journal-{deny}.jsonl")))?;
            // The first call recovers a restart: it comes before any session of this run exists.
            feed.signals(&mut core);
            let mut launching = crate::sessiontask::tests::launching("sh")?;
            launching.args = vec!["-c".into(), ASKING.into()];
            // A center with no desk: the end of its turn starts no second turn.
            launching.tag.record.role = Role::Center;
            launching.rule = Box::new(move |_| {
                Some(if deny {
                    Answer::Deny("outside the roots".into())
                } else {
                    Answer::Allow
                })
            });
            host.launch(launching)?;
            let ended = |core: &Core| core.events_after(0).iter().any(|r| r.event().kind == "session_result");
            let deadline = Instant::now() + Duration::from_secs(10);
            while !ended(&core) && Instant::now() < deadline {
                feed.signals(&mut core);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(ended(&core));
            let events = core.events_after(0).iter().map(|recorded| recorded.event());
            let triggers: Vec<_> = events.filter(|event| event.kind == GUARD_TRIGGER).collect();
            assert_eq!(triggers.len(), usize::from(deny));
            for event in triggers {
                assert_eq!(event.who.role, Role::Center);
                assert_eq!(event.who.session.as_deref(), Some("7"));
                assert_eq!(event.unit.as_deref(), Some("U-001"));
                assert_eq!(event.device.as_deref(), Some("device-a"));
                assert_eq!(event.data, Some(json!({"reason": "outside the roots"})));
            }
        }
        Ok(())
    }
}
