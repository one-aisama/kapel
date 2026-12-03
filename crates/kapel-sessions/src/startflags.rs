//! Start flags that carry the project's system into a session (R-005, R-002).

use serde_json::{Map, Value, json};

/// A project hook: a command run at a harness event for the tools the matcher names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionHook {
    /// The harness event, such as `PreToolUse`.
    pub event: String,
    /// The tool matcher.
    pub matcher: String,
    /// The command to run.
    pub command: String,
}

/// A subagent role the session may use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubRole {
    /// The name of the role.
    pub name: String,
    /// When to use it.
    pub description: String,
    /// Its system text.
    pub prompt: String,
}

/// What the project's system gives a session at start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionGift {
    /// Text for the system prompt; may be empty.
    pub prompt: String,
    /// The project hooks.
    pub hooks: Vec<SessionHook>,
    /// The subagent roles.
    pub agents: Vec<SubRole>,
}

/// The `--settings` value of the launch arguments cannot be merged.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the existing --settings value cannot be read: {0}")]
pub struct SettingsError(String);

/// The settings of the session: the existing ones, without harness memory, with the gift's hooks
/// added by event in their order.
fn merged_settings(existing: Option<&str>, hooks: &[SessionHook]) -> Result<Value, SettingsError> {
    let mut settings: Map<String, Value> = match existing {
        Some(text) => serde_json::from_str(text).map_err(|e| SettingsError(e.to_string()))?,
        None => Map::new(),
    };
    settings.insert("autoMemoryEnabled".into(), Value::Bool(false));
    for hook in hooks {
        let events = settings.entry("hooks").or_insert_with(|| json!({}));
        let Some(events) = events.as_object_mut() else {
            return Err(SettingsError("hooks is not an object".into()));
        };
        let entries = events.entry(hook.event.as_str()).or_insert_with(|| json!([]));
        let Some(entries) = entries.as_array_mut() else {
            return Err(SettingsError(format!("hooks of {} are not a list", hook.event)));
        };
        entries.push(json!({
            "matcher": hook.matcher,
            "hooks": [{"type": "command", "command": hook.command}],
        }));
    }
    Ok(Value::Object(settings))
}

/// The launch arguments with the project's system added: settings, system prompt, subagent roles
/// and Kapel's own tools as the only MCP server. The caller keeps `--setting-sources=`, so the
/// owner's personal files are not given.
pub fn gift_args(gift: &SessionGift, plan_text: &str, mut args: Vec<String>) -> Result<Vec<String>, SettingsError> {
    let existing = match args.iter().position(|arg| arg == "--settings") {
        Some(at) if at + 1 < args.len() => args.drain(at..=at + 1).nth(1),
        Some(_) => return Err(SettingsError("the value is missing".into())),
        None => None,
    };
    let settings = merged_settings(existing.as_deref(), &gift.hooks)?;
    args.extend(["--settings".to_owned(), settings.to_string()]);
    let texts = [gift.prompt.as_str(), plan_text];
    let system: Vec<&str> = texts.into_iter().filter(|text| !text.trim().is_empty()).collect();
    if !system.is_empty() {
        args.extend(["--append-system-prompt".to_owned(), system.join("\n\n")]);
    }
    if !gift.agents.is_empty() {
        let roles = gift.agents.iter().map(|role| {
            let body = json!({"description": role.description, "prompt": role.prompt});
            (role.name.clone(), body)
        });
        args.extend(["--agents".to_owned(), Value::Object(roles.collect()).to_string()]);
    }
    let servers = json!({"mcpServers": {"kapel": {"type": "sdk", "name": "kapel"}}});
    args.extend(["--mcp-config".to_owned(), servers.to_string()]);
    args.push("--strict-mcp-config".to_owned());
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The JSON value that follows the flag, which must occur exactly once.
    fn value_of(args: &[String], flag: &str) -> Value {
        assert_eq!(args.iter().filter(|arg| *arg == flag).count(), 1, "{flag}");
        let value = args.iter().skip_while(|arg| *arg != flag).nth(1);
        value.and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default()
    }

    fn hook(event: &str, command: &str) -> SessionHook {
        SessionHook {
            event: event.into(),
            matcher: "Bash".into(),
            command: command.into(),
        }
    }

    #[test]
    fn sandbox_settings_are_merged_with_the_gift() {
        let gift = SessionGift {
            prompt: "rules".into(),
            hooks: vec![hook("PreToolUse", "a"), hook("Stop", "b"), hook("PreToolUse", "c")],
            agents: vec![SubRole {
                name: "scout".into(),
                description: "reads".into(),
                prompt: "read".into(),
            }],
        };
        let before = ["--settings", r#"{"sandbox":{"enabled":true}}"#, "--add-dir=/work/a"];
        let args = gift_args(&gift, "plan", before.map(String::from).to_vec()).unwrap_or_default();
        let entry = |command: &str| json!({"matcher": "Bash", "hooks": [{"type": "command", "command": command}]});
        let settings = json!({
            "sandbox": {"enabled": true},
            "autoMemoryEnabled": false,
            "hooks": {"PreToolUse": [entry("a"), entry("c")], "Stop": [entry("b")]},
        });
        assert_eq!(value_of(&args, "--settings"), settings);
        assert_eq!(args[0], "--add-dir=/work/a");
        assert!(
            args.windows(2)
                .any(|w| w == ["--append-system-prompt", "rules\n\nplan"])
        );
        let agents = json!({"scout": {"description": "reads", "prompt": "read"}});
        assert_eq!(value_of(&args, "--agents"), agents);
        let servers = json!({"mcpServers": {"kapel": {"type": "sdk", "name": "kapel"}}});
        assert_eq!(value_of(&args, "--mcp-config"), servers);
        assert_eq!(args.last().map(String::as_str), Some("--strict-mcp-config"));
    }

    #[test]
    fn without_sandbox_settings_an_empty_gift_adds_no_prompt_hooks_or_agents() {
        let args = gift_args(&SessionGift::default(), " \n", Vec::new()).unwrap_or_default();
        assert_eq!(value_of(&args, "--settings"), json!({"autoMemoryEnabled": false}));
        assert!(!args.iter().any(|a| a == "--append-system-prompt" || a == "--agents"));
        assert_eq!(args.len(), 5);
    }

    #[test]
    fn unreadable_settings_are_an_error() {
        for before in [vec!["--settings", "{"], vec!["--settings", "[]"], vec!["--settings"]] {
            let args = before.into_iter().map(String::from).collect();
            assert!(gift_args(&SessionGift::default(), "plan", args).is_err());
        }
    }
}
