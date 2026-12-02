//! The hand-over text of the next central session, built from the journal (R-141).

use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_sessions::SessionRecord;

/// The text for the central session that follows `previous`; `None` when `previous` is no central session of the project.
pub fn handover_text(events: &[Recorded], project: &str, previous: &str) -> Option<String> {
    let mut found: Option<SessionRecord> = None;
    let mut lines = Vec::new();
    for event in events.iter().map(Recorded::event).filter(|e| e.project == project) {
        match event.kind.as_str() {
            "session_created" => {
                let Some(Ok(rec)) = event.data.clone().map(serde_json::from_value::<SessionRecord>) else {
                    continue;
                };
                if rec.role != Role::Center || rec.started_by.is_some() {
                    continue;
                }
                if found.is_some() {
                    break;
                }
                if rec.number == previous {
                    found = Some(rec);
                }
            }
            "center_decision" if found.is_some() => {
                let outcome = event.data.as_ref().and_then(|d| d["outcome"].as_str());
                let unit = event.unit.as_deref().unwrap_or("no unit");
                lines.push(format!("- {unit}: {}", outcome.unwrap_or("unknown")));
            }
            _ => {}
        }
    }
    let found = found?;
    let connection = found.connection.as_deref().unwrap_or("unknown connection");
    if lines.is_empty() {
        lines.push("no decisions recorded".into());
    }
    Some(format!(
        "Previous central session {} ran on {connection}. The new central session continues from the journal.\nDecisions of the previous session:\n{}\n",
        found.number,
        lines.join("\n")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::session::record_created;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_sessions::{Effort, Permissions, RoleVariant, SystemRef};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn rec(number: &str, role: Role, by: Option<&str>, connection: Option<&str>) -> SessionRecord {
        SessionRecord {
            number: number.into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
            started_by: by.map(Into::into),
            connection: connection.map(Into::into),
        }
    }

    fn decide(core: &mut Core, project: &str, unit: Option<&str>, outcome: Option<&str>) -> R {
        let data = outcome.map_or(serde_json::json!({}), |o| serde_json::json!({"outcome": o}));
        core.record(draft_in(project, "center_decision", Role::Center, unit, data))?;
        Ok(())
    }

    #[test]
    fn unknown_previous_gives_none() -> R {
        let dir = TestDir::new("handovertext", "none")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_created(&mut core, &rec("1", Role::Center, None, Some("a")), "p")?;
        record_created(&mut core, &rec("2", Role::Executor, None, None), "p")?;
        record_created(&mut core, &rec("3", Role::Center, Some("1"), None), "p")?;
        for (project, previous) in [("p", "9"), ("p", "2"), ("p", "3"), ("q", "1")] {
            assert_eq!(handover_text(core.events_after(0), project, previous), None);
        }
        Ok(())
    }

    #[test]
    fn lists_only_the_decisions_between_the_centers() -> R {
        let dir = TestDir::new("handovertext", "lines")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        core.record(draft_in(
            "p",
            "session_created",
            Role::Center,
            None,
            serde_json::json!({"number": "0"}),
        ))?;
        record_created(&mut core, &rec("1", Role::Center, None, None), "p")?;
        let bare = handover_text(core.events_after(0), "p", "1").ok_or("no text")?;
        assert!(bare.contains("session 1 ran on unknown connection"));
        assert!(bare.contains("continues from the journal"));
        assert!(bare.contains("no decisions recorded"));
        decide(&mut core, "p", Some("U-1"), Some("cut"))?;
        decide(&mut core, "p", None, None)?;
        decide(&mut core, "q", Some("U-7"), Some("other"))?;
        core.record(draft_in(
            "p",
            "session_created",
            Role::Center,
            None,
            serde_json::json!({}),
        ))?;
        record_created(&mut core, &rec("2", Role::Center, None, Some("b")), "p")?;
        decide(&mut core, "p", Some("U-2"), Some("late"))?;
        let text = handover_text(core.events_after(0), "p", "1").ok_or("no text")?;
        assert!(text.contains("- U-1: cut\n- no unit: unknown\n"));
        assert!(!text.contains("no decisions recorded"));
        for left_out in ["U-7", "U-2"] {
            assert!(!text.contains(left_out));
        }
        let next = handover_text(core.events_after(0), "p", "2").ok_or("no text")?;
        assert!(next.contains("ran on b") && next.contains("- U-2: late"));
        Ok(())
    }
}
