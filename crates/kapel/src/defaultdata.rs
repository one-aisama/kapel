//! Default system rules on language models and personal data, with the reviewer question on models (R-158).

use kapel_env::class::{Class, Element, ElementKind, Topic};

/// Rules: id, class, text.
const RULES: &[(&str, Class, &str)] = &[
    (
        "llm-untrusted-input",
        Class::Security,
        include_str!("../../../templates/default-system/rules/llm-untrusted-input.txt"),
    ),
    (
        "llm-output-checked",
        Class::Security,
        include_str!("../../../templates/default-system/rules/llm-output-checked.txt"),
    ),
    (
        "llm-limited-agency",
        Class::Security,
        include_str!("../../../templates/default-system/rules/llm-limited-agency.txt"),
    ),
    (
        "llm-no-secrets-in-prompt",
        Class::Security,
        include_str!("../../../templates/default-system/rules/llm-no-secrets-in-prompt.txt"),
    ),
    (
        "personal-minimum",
        Class::Security,
        include_str!("../../../templates/default-system/rules/personal-minimum.txt"),
    ),
    (
        "personal-purpose",
        Class::Security,
        include_str!("../../../templates/default-system/rules/personal-purpose.txt"),
    ),
    (
        "personal-retention",
        Class::Security,
        include_str!("../../../templates/default-system/rules/personal-retention.txt"),
    ),
    (
        "personal-not-logged",
        Class::Security,
        include_str!("../../../templates/default-system/rules/personal-not-logged.txt"),
    ),
    (
        "question-llm",
        Class::Quality,
        include_str!("../../../templates/default-system/rules/question-llm.txt"),
    ),
];

/// The rules and the question; their id prefix ties each to its optional setting.
pub fn elements() -> Vec<Element> {
    RULES
        .iter()
        .map(|(id, class, text)| Element {
            id: id.to_string(),
            kind: ElementKind::Rule,
            class: *class,
            topic: Topic::Other,
            enabled: true,
            text: text.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_wire::sessionexec::additions_of;

    #[test]
    fn the_review_gets_these_rules_only_while_their_settings_are_on() -> Result<(), String> {
        let package = crate::wire_register::default_package()?;
        for on in [false, true] {
            let added = additions_of(&package.elements, |name| {
                on && (name == "llm_app" || name == "personal_data")
            });
            let rules = added.security_rules.iter().map(|(id, _)| id.as_str());
            let questions = added.questions.iter().map(|q| q.id.as_str());
            let ids: Vec<_> = rules.chain(questions).collect();
            for (id, _, _) in RULES {
                assert_eq!(ids.contains(id), on, "{id}");
            }
        }
        Ok(())
    }
}
