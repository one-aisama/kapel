//! The shared event builder for all wiring modules.

use kapel_journal::{Event, Who};
use kapel_model::Role;
use serde_json::Value;

/// The event literal of the given project with seq 0; the caller sets the seq through `Core::record`.
pub(crate) fn draft_in(project: &str, kind: &str, role: Role, unit: Option<&str>, data: Value) -> Event {
    Event {
        seq: 0,
        kind: kind.to_string(),
        project: project.to_string(),
        who: Who {
            role,
            session: None,
            env: None,
            model: None,
        },
        unit: unit.map(str::to_string),
        attempt: None,
        run: None,
        device: None,
        commit: None,
        package_version: None,
        outcome: None,
        cause: None,
        data: Some(data),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn draft_in_sets_kind_unit_and_data_and_leaves_seq_zero() {
        let e = draft_in("p", "k", Role::Program, Some("U-1"), json!({"a": 1}));
        assert_eq!((e.seq, e.kind.as_str(), e.unit.as_deref()), (0, "k", Some("U-1")));
        assert_eq!(e.data, Some(json!({"a": 1})));
    }
}
