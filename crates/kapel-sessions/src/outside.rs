//! Sessions started outside Kapel: listed apart and never taken over (R-009).

use crate::registry::Registry;
use serde::Deserialize;
use serde_json::{Map, Value};

/// One entry of the array printed by `claude agents --json`; unknown fields are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SeenSession {
    pub session_id: Option<String>,
    pub cwd: String,
    pub kind: String,
    /// Unix time in milliseconds.
    pub started_at: u64,
    /// Present while the process is alive.
    pub pid: Option<u32>,
    pub name: Option<String>,
    pub state: Option<String>,
    pub status: Option<String>,
}

/// The listing text is not an array of session entries with the expected types.
#[derive(Debug, thiserror::Error)]
#[error("bad session listing: {0}")]
pub struct ListingError(#[from] serde_json::Error);

/// A session Kapel did not start. It has no Kapel number and no session record,
/// so no Kapel session operation can take it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideSession {
    pub harness_id: Option<String>,
    pub folder: String,
    pub kind: String,
    pub started_at_ms: u64,
    pub name: Option<String>,
}

/// Parse the text of the listing; the caller supplies it.
pub fn parse_listing(json: &str) -> Result<Vec<SeenSession>, ListingError> {
    // Objects first: a derived struct would also accept an array of its field values.
    let entries: Vec<Map<String, Value>> = serde_json::from_str(json)?;
    entries
        .into_iter()
        .map(|entry| Ok(serde_json::from_value(Value::Object(entry))?))
        .collect()
}

/// The sessions still open whose harness id no registry entry has, in listing order.
/// An entry without a harness id is outside: Kapel cannot prove it is its own.
pub fn outside_sessions(registry: &Registry, seen: &[SeenSession]) -> Vec<OutsideSession> {
    seen.iter()
        .filter(|s| s.pid.is_some() || matches!(s.state.as_deref(), Some("working" | "blocked")))
        .filter(|s| {
            let id = s.session_id.as_deref();
            id.and_then(|id| registry.by_harness_id(id)).is_none()
        })
        .map(|s| OutsideSession {
            harness_id: s.session_id.clone(),
            folder: s.cwd.clone(),
            kind: s.kind.clone(),
            started_at_ms: s.started_at,
            name: s.name.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::params::{Effort, Permissions, RoleVariant, SystemRef};
    use crate::record::SessionRecord;
    use crate::registry::created_event;
    use kapel_journal::{Journal, Recorded};
    use kapel_model::Role;
    use serde_json::json;

    /// A registry with one Kapel session whose harness id is "h-own".
    fn own_registry() -> Registry {
        let record = SessionRecord {
            number: "1".into(),
            device: "dev-a".into(),
            folder: "/work/p".into(),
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
        };
        let mut init = created_event(&record, "p");
        init.kind = "session_init".into();
        init.data = json!({"harness_session": "h-own"});
        let path = std::env::temp_dir().join(format!("kapel-outside-{}.jsonl", std::process::id()));
        drop(std::fs::remove_file(&path));
        let mut journal = Journal::open(&path).unwrap();
        let events: Vec<Recorded> = [created_event(&record, "p"), init]
            .into_iter()
            .zip(1u64..)
            .map(|(event, seq)| journal.append(event.into_event(seq)).unwrap())
            .collect();
        drop(std::fs::remove_file(&path));
        Registry::from_events(&events)
    }

    #[test]
    fn only_open_sessions_that_are_not_kapels_are_listed_in_order() {
        let text = r#"[
            {"sessionId":"h-own","cwd":"/work/p","kind":"interactive","startedAt":1,"pid":10},
            {"sessionId":"h-far","cwd":"/work/q","kind":"interactive","startedAt":2,"pid":11,
             "name":"n","status":"idle","extra":{"a":1}},
            {"sessionId":"h-done","cwd":"/work/p","kind":"background","startedAt":3,"state":"done"},
            {"sessionId":"h-wait","cwd":"/work/p","kind":"background","startedAt":4,"state":"blocked"},
            {"cwd":"/work/r","kind":"background","startedAt":5,"state":"working"}
        ]"#;
        let found = outside_sessions(&own_registry(), &parse_listing(text).unwrap());
        let ids: Vec<Option<&str>> = found.iter().map(|s| s.harness_id.as_deref()).collect();
        assert_eq!(ids, [Some("h-far"), Some("h-wait"), None]);
        let foreign = OutsideSession {
            harness_id: Some("h-far".into()),
            folder: "/work/q".into(),
            kind: "interactive".into(),
            started_at_ms: 2,
            name: Some("n".into()),
        };
        assert_eq!(found[0], foreign);
    }

    #[test]
    fn bad_json_is_refused() {
        let bad = [
            "not json",
            r#"{"cwd":"/work/p","kind":"interactive","startedAt":1}"#,
            r#"[{"cwd":"/work/p","kind":"interactive","startedAt":"1"}]"#,
            r#"[{"kind":"interactive","startedAt":1}]"#,
            r#"[[null,"/work/p","interactive",1,null,null,null,null]]"#,
        ];
        for text in bad {
            assert!(parse_listing(text).is_err(), "{text}");
        }
    }
}
