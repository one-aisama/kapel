//! Map the session stream into journal events (R-007); no text and no tool input values are copied.

use crate::record::SessionRecord;
use kapel_claude::{Incoming, Turn};
use kapel_journal::{Event, Who};
use kapel_model::EnvValue;
use serde_json::{Value, json};

/// An event before it gets its number: kind, who, device and data.
#[derive(Debug, Clone, PartialEq)]
pub struct NewEvent {
    pub kind: String,
    pub project: String,
    pub who: Who,
    pub device: String,
    pub package_version: Option<String>,
    pub data: Value,
}

impl NewEvent {
    /// Build the journal event; the journal sets the time on write.
    pub fn into_event(self, seq: u64) -> Event {
        Event {
            seq,
            kind: self.kind,
            project: self.project,
            who: self.who,
            unit: None,
            attempt: None,
            run: None,
            device: Some(self.device),
            commit: None,
            package_version: self.package_version,
            outcome: None,
            cause: None,
            data: Some(self.data),
        }
    }
}

/// Events for one incoming stream item of a session; `Other` gives none.
pub fn map_incoming(rec: &SessionRecord, project: &str, incoming: &Incoming) -> Vec<NewEvent> {
    let ev = |kind: &str, data: Value| NewEvent {
        kind: kind.into(),
        project: project.into(),
        who: Who {
            role: rec.role,
            session: Some(rec.number.clone()),
            env: None,
            model: Some(EnvValue::Value(rec.model.clone())),
        },
        device: rec.device.clone(),
        package_version: Some(rec.system.package_version.clone()),
        data: with_origin(data, rec),
    };
    match incoming {
        Incoming::Init {
            model, capabilities, ..
        } => {
            vec![ev(
                "session_init",
                json!({"model": model, "capabilities": capabilities}),
            )]
        }
        Incoming::Result { subtype, is_error, .. } => {
            vec![ev("session_result", json!({"subtype": subtype, "is_error": is_error}))]
        }
        Incoming::CanUseTool { tool_name, input, .. } => {
            let keys: Vec<&String> = input.as_object().map(|o| o.keys().collect()).unwrap_or_default();
            vec![ev("permission_request", json!({"tool": tool_name, "keys": keys}))]
        }
        Incoming::HookCallback { callback_id, .. } => vec![ev("hook_callback", json!({"callback_id": callback_id}))],
        Incoming::Turn(Turn::CompactBoundary) => vec![ev("compaction", json!({}))],
        Incoming::Turn(Turn::RateLimit { kind, status }) => {
            vec![ev("rate_limit", json!({"kind": kind, "status": status}))]
        }
        _ => vec![],
    }
}

fn with_origin(mut data: Value, rec: &SessionRecord) -> Value {
    if let Some(o) = data.as_object_mut() {
        o.insert("session".into(), rec.number.clone().into());
        o.insert("device".into(), rec.device.clone().into());
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{Effort, Permissions, RoleVariant, SystemRef};
    use kapel_model::Role;

    fn rec() -> SessionRecord {
        SessionRecord {
            number: "S-1".into(),
            device: "dev-a".into(),
            folder: "f".into(),
            role: Role::Executor,
            model: "m1".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            system: SystemRef {
                name: "sys".into(),
                package_version: "1.2".into(),
            },
            variant: RoleVariant::Executor,
            resumes: None,
        }
    }
    fn inc(v: Value) -> Incoming {
        kapel_claude::parse_line(&v.to_string()).unwrap_or(Incoming::Other(Value::Null))
    }
    fn kinds(items: &[Value]) -> Vec<NewEvent> {
        items
            .iter()
            .flat_map(|i| map_incoming(&rec(), "p", &inc(i.clone())))
            .collect()
    }
    #[test]
    fn init_and_result_carry_session_and_device() {
        let evs = kinds(&[
            json!({"type": "system", "subtype": "init", "model": "m", "capabilities": ["a"]}),
            json!({"type": "result", "subtype": "success", "is_error": false}),
        ]);
        let k: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(k, ["session_init", "session_result"]);
        for e in &evs {
            assert_eq!(e.data["session"], "S-1");
            assert_eq!(e.data["device"], "dev-a");
            assert_eq!(e.who.session.as_deref(), Some("S-1"));
            assert_eq!(e.device, "dev-a");
        }
        assert_eq!(evs[0].data["model"], "m");
        assert_eq!(evs[0].data["capabilities"], json!(["a"]));
        assert_eq!(evs[1].data["subtype"], "success");
        assert_eq!(evs[1].data["is_error"], false);
        let err = kinds(&[json!({"type": "result", "subtype": "error", "is_error": true})]);
        assert_eq!(err[0].data["is_error"], true);
    }

    fn req(sub: &str, input: Value) -> Value {
        json!({"type": "control_request", "request_id": "r", "request": {"subtype": sub, "tool_name": "Bash", "callback_id": "c1", "input": input}})
    }

    #[test]
    fn new_kinds_carry_session_and_device() {
        let evs = kinds(&[
            req("can_use_tool", json!({"command": "x"})),
            req("hook_callback", json!({})),
            json!({"type": "system", "subtype": "compact_boundary"}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"rateLimitType": "k", "status": "ok"}}),
        ]);
        let k: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(k, ["permission_request", "hook_callback", "compaction", "rate_limit"]);
        for e in &evs {
            assert_eq!(e.data["session"], "S-1");
            assert_eq!(e.data["device"], "dev-a");
            assert_eq!(e.who.session.as_deref(), Some("S-1"));
            assert_eq!(e.device, "dev-a");
        }
        assert_eq!(evs[0].data["tool"], "Bash");
        assert_eq!(evs[1].data["callback_id"], "c1");
        assert_eq!(evs[3].data["kind"], "k");
        assert_eq!(evs[3].data["status"], "ok");
    }

    #[test]
    fn tool_input_values_never_reach_events() -> Result<(), serde_json::Error> {
        let all = kinds(&[req("can_use_tool", json!({"command": "SECRET-VALUE"}))]);
        assert!(!serde_json::to_string(&all.iter().map(|e| &e.data).collect::<Vec<_>>())?.contains("SECRET-VALUE"));
        assert_eq!(all[0].data["keys"], json!(["command"]));
        Ok(())
    }

    #[test]
    fn other_gives_nothing_and_into_event_keeps_fields() {
        assert!(kinds(&[json!({"type": "weird"})]).is_empty());
        let e = map_incoming(&rec(), "proj", &inc(json!({"type": "result", "subtype": "success"})))
            .remove(0)
            .into_event(9);
        assert_eq!(
            (e.seq, e.project.as_str(), e.kind.as_str()),
            (9, "proj", "session_result")
        );
        assert_eq!(e.package_version.as_deref(), Some("1.2"));
        assert_eq!(e.who.env, None);
        assert_eq!(e.data.as_ref().map(|d| d["subtype"].clone()), Some(json!("success")));
        assert_eq!(e.data.as_ref().map(|d| d["session"].clone()), Some(json!("S-1")));
        assert_eq!(e.device.as_deref(), Some("dev-a"));
        assert_eq!(e.who.role, Role::Executor);
        assert_eq!(e.who.session.as_deref(), Some("S-1"));
        assert_eq!(e.who.model, Some(EnvValue::Value("m1".into())));
    }
}
