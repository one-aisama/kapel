//! Which rules of an optional setting apply: only those whose setting is on (R-158, R-160).

/// The optional setting the rule or question `id` belongs to, if it belongs to one.
pub fn setting_of(id: &str) -> Option<&'static str> {
    [
        ("llm-", "llm_app"),
        ("question-llm", "llm_app"),
        ("personal-", "personal_data"),
        ("telemetry-", "telemetry_skeleton"),
    ]
    .into_iter()
    .find_map(|(prefix, setting)| id.starts_with(prefix).then_some(setting))
}

/// Whether the element `id` applies: it belongs to no optional setting, or `on` says its setting is on.
pub fn applies(id: &str, on: impl Fn(&str) -> bool) -> bool {
    setting_of(id).is_none_or(on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefixed_element_applies_only_while_its_setting_is_on() {
        for (id, setting) in [
            ("llm-output", "llm_app"),
            ("question-llm", "llm_app"),
            ("personal-erase", "personal_data"),
            ("telemetry-traces", "telemetry_skeleton"),
        ] {
            assert!(applies(id, |name| name == setting), "{id}");
            assert!(!applies(id, |name| name != setting), "{id}");
        }
        assert!(applies("sec-secrets", |_| false));
    }
}
