//! Map the session stream into journal events (R-007); no text and no tool input values are copied.

use crate::record::SessionRecord;
use kapel_claude::{Incoming, Turn};
use kapel_journal::{Event, Who};
use kapel_metrics::kind::{CONTEXT_USE, RULES_LOADED, SESSION_STARTED, TOKENS_USED};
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

/// Events for one incoming stream item of a session; `Other` gives none. An init line also says what the stream does
/// not report: the size of the permanent context and the loaded rules are explicit 'no data' (R-131). A result with
/// usage also gives the tokens of the turn and, when both numbers are known, the context use (R-105, R-126).
pub fn map_incoming(rec: &SessionRecord, project: &str, incoming: &Incoming) -> Vec<NewEvent> {
    let ev = |kind: &str, data: Value| new_event(rec, project, kind, data);
    match incoming {
        Incoming::Init {
            session_id,
            model,
            capabilities,
            version,
        } => {
            let mut data = json!({"model": model, "capabilities": capabilities});
            if let (false, Some(o)) = (session_id.is_empty(), data.as_object_mut()) {
                o.insert("harness_session".into(), json!(session_id));
            }
            if let (false, Some(o)) = (version.is_empty(), data.as_object_mut()) {
                o.insert("version".into(), json!(version));
            }
            vec![
                ev("session_init", data),
                ev(SESSION_STARTED, json!({"no_data": ["context_chars"]})),
                ev(RULES_LOADED, json!({"no_data": ["rules"]})),
            ]
        }
        Incoming::Result {
            subtype,
            is_error,
            usage,
            ..
        } => {
            let mut out = vec![ev("session_result", json!({"subtype": subtype, "is_error": is_error}))];
            if let Some(usage) = usage {
                out.push(ev(TOKENS_USED, json!({"tokens": usage.tokens})));
                if let (Some(used), Some(available)) = (usage.context_used, usage.context_window) {
                    out.push(ev(CONTEXT_USE, json!({"used": used, "available": available})));
                }
            }
            out
        }
        Incoming::CanUseTool { tool_name, input, .. } => {
            let keys: Vec<&String> = input.as_object().map(|o| o.keys().collect()).unwrap_or_default();
            vec![ev("permission_request", json!({"tool": tool_name, "keys": keys}))]
        }
        Incoming::HookCallback { callback_id, .. } => vec![ev("hook_callback", json!({"callback_id": callback_id}))],
        Incoming::Turn(Turn::CompactBoundary) => vec![ev("compaction", json!({}))],
        Incoming::Turn(Turn::RateLimit {
            kind,
            status,
            resets_at,
            utilization_percent,
        }) => {
            let mut data = json!({"kind": kind, "status": status});
            if let (Some(t), Some(o)) = (resets_at, data.as_object_mut()) {
                o.insert("resets_at".into(), json!(t));
            }
            if let (Some(p), Some(o)) = (utilization_percent, data.as_object_mut()) {
                o.insert("percent".into(), json!(p));
            }
            vec![ev("rate_limit", data)]
        }
        Incoming::Turn(Turn::Message {
            role,
            text,
            tool_uses,
            parent_tool_use_id,
            ..
        }) => {
            let mut out = vec![];
            let link = |mut data: Value| {
                if let (Some(parent), Some(o)) = (parent_tool_use_id, data.as_object_mut()) {
                    o.insert("parent_tool_use_id".into(), json!(parent));
                }
                data
            };
            if !text.is_empty() {
                let chars: usize = text.iter().map(|t| t.chars().count()).sum();
                out.push(ev(
                    "assistant_text",
                    link(json!({"role": role, "blocks": text.len(), "chars": chars})),
                ));
            }
            for (name, id) in tool_uses {
                out.push(ev("tool_call", link(json!({"role": role, "name": name, "id": id}))));
            }
            if let Some(parent) = parent_tool_use_id {
                out.push(ev(
                    "subagent_message",
                    json!({"role": role, "parent_tool_use_id": parent}),
                ));
            }
            out
        }
        _ => vec![],
    }
}

/// One event of a session: who, device and package version come from the record.
pub(crate) fn new_event(rec: &SessionRecord, project: &str, kind: &str, data: Value) -> NewEvent {
    NewEvent {
        kind: kind.into(),
        project: project.into(),
        who: Who {
            role: rec.role,
            session: Some(rec.number.clone()),
            env: Some(EnvValue::Value(crate::HARNESS.into())),
            model: Some(EnvValue::Value(rec.model.clone())),
        },
        device: rec.device.clone(),
        package_version: Some(rec.system.package_version.clone()),
        data: with_origin(data, rec),
    }
}

fn with_origin(mut data: Value, rec: &SessionRecord) -> Value {
    if let Some(o) = data.as_object_mut() {
        o.insert("session".into(), rec.number.clone().into());
        o.insert("device".into(), rec.device.clone().into());
        if let Some(connection) = &rec.connection {
            o.insert("connection".into(), connection.clone().into());
        }
    }
    data
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::params::{Effort, Permissions, RoleVariant, SystemRef};
    use kapel_model::Role;

    pub(crate) fn rec() -> SessionRecord {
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
            started_by: None,
            connection: None,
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
        assert_eq!(k, ["session_init", "session_started", "rules_loaded", "session_result"]);
        for e in &evs {
            assert_eq!(e.data["session"], "S-1");
            assert_eq!(e.data["device"], "dev-a");
            assert_eq!(e.who.session.as_deref(), Some("S-1"));
            assert_eq!(e.device, "dev-a");
        }
        assert_eq!(evs[0].data["model"], "m");
        assert_eq!(evs[0].data["capabilities"], json!(["a"]));
        assert_eq!(evs[3].data["subtype"], "success");
        assert_eq!(evs[3].data["is_error"], false);
        let err = kinds(&[json!({"type": "result", "subtype": "error", "is_error": true})]);
        assert_eq!(err[0].data["is_error"], true);
    }

    #[test]
    fn result_with_usage_gives_tokens_and_context_use() {
        let evs = kinds(&[json!({
            "type": "result",
            "subtype": "success",
            "usage": {"input_tokens": 3, "output_tokens": 4, "iterations": [{"input_tokens": 2, "output_tokens": 1}]},
            "modelUsage": {"m1": {"contextWindow": 200}}
        })]);
        let k: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(k, ["session_result", "tokens_used", "context_use"]);
        assert_eq!(evs[1].data["tokens"], 7);
        assert_eq!(
            (&evs[2].data["used"], &evs[2].data["available"]),
            (&json!(3), &json!(200))
        );
        for e in &evs {
            assert_eq!(e.data["session"], "S-1");
            assert_eq!(e.who.model, Some(EnvValue::Value("m1".into())));
        }
    }

    #[test]
    fn result_gives_no_event_for_numbers_it_does_not_carry() {
        let result = |extra: Value| {
            let mut line = json!({"type": "result", "subtype": "success"});
            if let (Some(line), Value::Object(extra)) = (line.as_object_mut(), extra) {
                line.extend(extra);
            }
            let evs = kinds(&[line]);
            evs.into_iter().map(|e| e.kind).collect::<Vec<_>>()
        };
        assert_eq!(result(json!({})), ["session_result"]);
        let no_window = json!({"usage": {"input_tokens": 1, "iterations": [{"input_tokens": 1}]}});
        assert_eq!(result(no_window), ["session_result", "tokens_used"]);
        let no_used = json!({"usage": {"input_tokens": 1}, "modelUsage": {"m1": {"contextWindow": 200}}});
        assert_eq!(result(no_used), ["session_result", "tokens_used"]);
    }

    #[test]
    fn events_name_the_connection_only_when_the_record_has_one() {
        let result = inc(json!({"type": "result", "subtype": "success"}));
        for connection in [Some("conn-a"), None] {
            let mut r = rec();
            r.connection = connection.map(str::to_string);
            let mut events = map_incoming(&r, "p", &result);
            events.push(crate::registry::created_event(&r, "p"));
            assert_eq!(events.len(), 2);
            for e in &events {
                assert_eq!(e.data.get("connection").and_then(Value::as_str), connection);
                assert_eq!(e.who.env, Some(EnvValue::Value("claude-code".into())));
            }
        }
    }

    #[test]
    fn init_carries_the_harness_session_id_only_when_present() {
        let evs = kinds(&[
            json!({"type": "system", "subtype": "init", "session_id": "h-1", "model": "m"}),
            json!({"type": "system", "subtype": "init", "session_id": "", "model": "m"}),
            json!({"type": "system", "subtype": "init", "model": "m"}),
        ]);
        assert_eq!(evs.len(), 9);
        assert_eq!(evs[0].data["harness_session"], "h-1");
        assert_eq!(evs[0].data["session"], "S-1");
        assert!(evs[1..].iter().all(|e| e.data.get("harness_session").is_none()));
    }

    #[test]
    fn init_carries_the_version_only_when_present() {
        let evs = kinds(&[
            json!({"type": "system", "subtype": "init", "claude_code_version": "1.2.3"}),
            json!({"type": "system", "subtype": "init"}),
        ]);
        assert_eq!(evs.len(), 6);
        assert_eq!(evs[0].data["version"], "1.2.3");
        assert_eq!(evs[3].data.get("version"), None);
    }

    #[test]
    fn init_says_no_data_for_what_the_stream_does_not_report() -> Result<(), Box<dyn std::error::Error>> {
        let evs = kinds(&[json!({"type": "system", "subtype": "init", "model": "m"})]);
        assert_eq!(evs[1].data["no_data"], json!(["context_chars"]));
        assert_eq!(evs[2].data["no_data"], json!(["rules"]));
        let path = std::env::temp_dir().join(format!("kapel-stream-{}.jsonl", std::process::id()));
        drop(std::fs::remove_file(&path));
        let mut journal = kapel_journal::Journal::open(&path)?;
        for (new, seq) in evs.into_iter().zip(1u64..) {
            journal.append(new.into_event(seq))?;
        }
        let events = kapel_journal::read_all(&path)?.events;
        std::fs::remove_file(&path)?;
        let rules = kapel_metrics::RulesLoaded {
            session: "S-1".into(),
            rules: None,
        };
        assert_eq!(kapel_metrics::rules_loaded(&events), [rules]);
        let size = kapel_metrics::ContextSize {
            role: Role::Executor,
            chars: None,
        };
        assert_eq!(kapel_metrics::context_sizes(&events), [size]);
        Ok(())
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
    fn rate_limit_carries_the_reset_time_only_when_known() {
        let evs = kinds(&[
            json!({"type": "rate_limit_event", "rate_limit_info": {"rateLimitType": "k", "status": "rejected", "resetsAt": 1_796_504_400_u64}}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"rateLimitType": "k", "status": "rejected"}}),
        ]);
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].data["resets_at"], json!(1_796_504_400_u64));
        assert_eq!(evs[1].data.get("resets_at"), None);
        for e in &evs {
            assert_eq!(e.kind, "rate_limit");
            assert_eq!(e.data["kind"], "k");
            assert_eq!(e.data["status"], "rejected");
        }
    }

    #[test]
    fn rate_limit_carries_the_percent_only_when_known() {
        let evs = kinds(&[
            json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "utilization": 0.98}}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed", "unifiedWindows": {"seven_day": {"utilization": 0.11}}}}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed"}}),
        ]);
        assert_eq!(evs.len(), 3);
        assert_eq!(evs[0].data["percent"], 98);
        assert_eq!(evs[1].data["percent"], 11);
        assert_eq!(evs[2].data.get("percent"), None);
    }

    #[test]
    fn tool_input_values_never_reach_events() -> Result<(), serde_json::Error> {
        let all = kinds(&[req("can_use_tool", json!({"command": "SECRET-VALUE"}))]);
        assert!(!serde_json::to_string(&all.iter().map(|e| &e.data).collect::<Vec<_>>())?.contains("SECRET-VALUE"));
        assert_eq!(all[0].data["keys"], json!(["command"]));
        let events: Vec<Event> = all.into_iter().map(|e| e.into_event(1)).collect();
        assert!(!serde_json::to_string(&events)?.contains("SECRET-VALUE"));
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
        assert_eq!(e.who.env, Some(EnvValue::Value("claude-code".into())));
        assert_eq!(e.data.as_ref().map(|d| d["subtype"].clone()), Some(json!("success")));
        assert_eq!(e.data.as_ref().map(|d| d["session"].clone()), Some(json!("S-1")));
        assert_eq!(e.device.as_deref(), Some("dev-a"));
        assert_eq!(e.who.role, Role::Executor);
        assert_eq!(e.who.session.as_deref(), Some("S-1"));
        assert_eq!(e.who.model, Some(EnvValue::Value("m1".into())));
    }

    #[test]
    fn message_turn_gives_events_without_text() -> Result<(), serde_json::Error> {
        let content = json!([
            {"type": "text", "text": "TOP-SECRET-TEXT"},
            {"type": "text", "text": "ab"},
            {"type": "tool_use", "name": "Bash", "id": "tu1", "input": {"command": "TOP-SECRET-INPUT"}}
        ]);
        let evs = kinds(&[
            json!({"type": "assistant", "message": {"content": content}}),
            json!({"type": "user", "parent_tool_use_id": "tu1", "message": {"content": [{"type": "text", "text": "TOP-SECRET-SUB"}]}}),
            json!({"type": "system", "subtype": "compact_boundary"}),
        ]);
        let k: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            k,
            [
                "assistant_text",
                "tool_call",
                "assistant_text",
                "subagent_message",
                "compaction"
            ]
        );
        for e in &evs {
            assert_eq!(e.data["session"], "S-1");
        }
        assert_eq!(evs[0].data["blocks"], 2);
        assert_eq!(evs[0].data["chars"], 17);
        assert_eq!(
            (evs[1].data["name"].clone(), evs[1].data["id"].clone()),
            (json!("Bash"), json!("tu1"))
        );
        assert_eq!(evs[2].data["role"], "user");
        assert_eq!(evs[3].data["parent_tool_use_id"], "tu1");
        let whole: Vec<Event> = evs.into_iter().map(|e| e.into_event(1)).collect();
        let text = serde_json::to_string(&whole)?;
        assert!(!text.contains("TOP-SECRET"));
        assert_eq!(whole[1].package_version.as_deref(), Some("1.2"));
        Ok(())
    }

    fn assistant(content: Value, parent: Option<&str>) -> Value {
        json!({"type": "assistant", "parent_tool_use_id": parent, "message": {"content": content}})
    }

    #[test]
    fn tool_only_message_gives_no_text_event() {
        let evs = kinds(&[assistant(
            json!([{"type": "tool_use", "name": "Bash", "id": "t1", "input": {}}]),
            None,
        )]);
        let k: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(k, ["tool_call"]);
    }

    #[test]
    fn two_tool_uses_give_two_tool_calls() {
        let content = json!([
            {"type": "tool_use", "name": "Bash", "id": "t1", "input": {}},
            {"type": "tool_use", "name": "Read", "id": "t2", "input": {}}
        ]);
        let evs = kinds(&[assistant(content, None)]);
        let pairs: Vec<(&str, &str)> = evs
            .iter()
            .filter_map(|e| Some((e.data["name"].as_str()?, e.data["id"].as_str()?)))
            .collect();
        assert_eq!(pairs, [("Bash", "t1"), ("Read", "t2")]);
        assert!(evs.iter().all(|e| e.kind == "tool_call"));
    }

    #[test]
    fn chars_count_characters_not_bytes() {
        let evs = kinds(&[assistant(json!([{"type": "text", "text": "héllo"}]), None)]);
        assert_eq!(evs[0].data["chars"], 5);
    }

    #[test]
    fn subagent_events_carry_parent_link() {
        let content = json!([
            {"type": "text", "text": "hi"},
            {"type": "tool_use", "name": "Bash", "id": "t1", "input": {}}
        ]);
        let sub = kinds(&[assistant(content.clone(), Some("p1"))]);
        let k: Vec<&str> = sub.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(k, ["assistant_text", "tool_call", "subagent_message"]);
        assert_eq!(sub[0].data["parent_tool_use_id"], "p1");
        assert_eq!(sub[1].data["parent_tool_use_id"], "p1");
        let main = kinds(&[assistant(content, None)]);
        assert!(main.iter().all(|e| e.data.get("parent_tool_use_id").is_none()));
    }

    #[test]
    fn user_role_subagent_message_carries_link() {
        let user = json!({"type": "user", "parent_tool_use_id": "p2", "message": {"content": [{"type": "text", "text": "x"}]}});
        let evs = kinds(&[user]);
        let k: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(k, ["assistant_text", "subagent_message"]);
        assert_eq!(evs[0].data["role"], "user");
        assert!(evs.iter().all(|e| e.data["parent_tool_use_id"] == "p2"));
    }
}
