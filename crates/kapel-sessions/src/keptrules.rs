//! Kapel's security rules in the settings of a launch that skips the harness questions (R-004, R-006, R-088).

use serde_json::{Map, Value, json};

use crate::decision::{Class, Effect, PermRule};

/// The launch arguments whose `--settings` value also makes the harness ask for the tools of the
/// security asks and deny the tools of the deny rules. With neither, the arguments stay as given.
/// An existing value that is a JSON object is merged. One that is not (a file path, broken text)
/// cannot be merged and is not kept next to a second flag, where the harness could pick either:
/// it is replaced, so there is exactly one `--settings` and it always carries the rules.
pub fn keep_rules(mut args: Vec<String>, rules: &[PermRule]) -> Vec<String> {
    let tools = |effect: Effect, class: Option<Class>| -> Vec<Value> {
        let hit = rules
            .iter()
            .filter(|r| r.effect == effect && (class.is_none() || r.class == class));
        hit.map(|r| Value::String(r.tool.clone())).collect()
    };
    let lists = [
        ("ask", tools(Effect::Ask, Some(Class::Security))),
        ("deny", tools(Effect::Deny, None)),
    ];
    if lists.iter().all(|(_, tools)| tools.is_empty()) {
        return args;
    }
    let at = args.iter().position(|arg| arg == "--settings").map(|flag| flag + 1);
    let existing = at.and_then(|at| serde_json::from_str::<Map<String, Value>>(args.get(at)?).ok());
    let mut settings = Value::Object(existing.unwrap_or_default());
    let permissions = &mut settings["permissions"];
    if !permissions.is_object() {
        *permissions = json!({});
    }
    for (key, tools) in lists.into_iter().filter(|(_, tools)| !tools.is_empty()) {
        let list = &mut permissions[key];
        match list.as_array_mut() {
            Some(list) => list.extend(tools),
            None => *list = Value::Array(tools),
        }
    }
    match at.and_then(|at| args.get_mut(at)) {
        Some(value) => *value = settings.to_string(),
        None => args.extend(["--settings".to_owned(), settings.to_string()]),
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Vec<PermRule> {
        let rule = |tool: &str, effect, class| PermRule {
            tool: tool.into(),
            effect,
            class,
        };
        vec![
            rule("Read", Effect::Allow, None),
            rule("WebFetch", Effect::Ask, Some(Class::Security)),
            rule("Task", Effect::Ask, Some(Class::Other)),
            rule("Bash", Effect::Deny, None),
        ]
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn an_existing_settings_value_is_merged() {
        let before = r#"{"sandbox":{"enabled":true},"permissions":{"ask":["Edit"]}}"#;
        let args = keep_rules(strings(&["--settings", before, "--add-dir=/work/a"]), &rules());
        assert_eq!(args.len(), 3, "{args:?}");
        assert_eq!(
            (args[0].as_str(), args[2].as_str()),
            ("--settings", "--add-dir=/work/a")
        );
        let settings: Value = serde_json::from_str(&args[1]).unwrap_or_default();
        let permissions = json!({"ask": ["Edit", "WebFetch"], "deny": ["Bash"]});
        assert_eq!(
            settings,
            json!({"sandbox": {"enabled": true}, "permissions": permissions})
        );
    }

    #[test]
    fn a_settings_value_that_is_not_an_object_is_replaced() {
        for before in ["/work/settings.json", "[1]", "{broken"] {
            let args = keep_rules(strings(&["--settings", before, "--add-dir=/work/a"]), &rules());
            assert_eq!(args.len(), 3, "{args:?}");
            assert_eq!(args.iter().filter(|arg| *arg == "--settings").count(), 1, "{args:?}");
            let settings: Value = serde_json::from_str(&args[1]).unwrap_or_default();
            let permissions = json!({"ask": ["WebFetch"], "deny": ["Bash"]});
            assert_eq!(settings, json!({"permissions": permissions}), "{before}");
        }
    }

    #[test]
    fn the_flag_is_added_when_there_is_none() {
        let args = keep_rules(strings(&["--add-dir=/work/a"]), &rules());
        assert_eq!(args.len(), 3, "{args:?}");
        assert_eq!(args[..2], ["--add-dir=/work/a", "--settings"]);
        let settings: Value = serde_json::from_str(&args[2]).unwrap_or_default();
        assert_eq!(
            settings,
            json!({"permissions": {"ask": ["WebFetch"], "deny": ["Bash"]}})
        );
    }

    #[test]
    fn nothing_is_added_without_a_security_ask_or_a_deny() {
        let quiet = &rules()[..1];
        assert_eq!(keep_rules(Vec::new(), quiet), Vec::<String>::new());
        let before = strings(&["--settings", "{}"]);
        assert_eq!(keep_rules(before.clone(), &rules()[2..3]), before);
    }
}
