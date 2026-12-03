//! Push guard: reads from a command whether a git push in it may write the main branch (R-077).

use kapel_claude::Incoming;
use kapel_claude::outgoing::is_pre_tool_use;
use kapel_claude::session::{Answer, Rule};
use kapel_merge::protect::{RefUpdate, UpdateKind, Writer, check_update};
use serde_json::Value;

/// `rule` behind the push guard: a `Bash` permission request or `PreToolUse` callback whose command
/// has a refusal is denied with it; every other message goes to `rule`.
pub fn guard_main(main_branch: String, mut rule: Rule) -> Rule {
    Box::new(move |incoming| {
        let refusal = |input: &Value| {
            let command = input["command"].as_str()?;
            push_refusal(&main_branch, command)
        };
        let denied = match incoming {
            Incoming::CanUseTool { tool_name, input, .. } if tool_name == "Bash" => refusal(input).map(Answer::Deny),
            Incoming::HookCallback { input, .. } if is_pre_tool_use(input) && input["tool_name"] == "Bash" => {
                refusal(&input["tool_input"]).map(Answer::HookDeny)
            }
            _ => None,
        };
        denied.or_else(|| rule(incoming))
    })
}

/// The refusal text if `command` holds a git push that may write `main_branch`.
///
/// The command is read lexically, there is no shell parser: aliases, variables, scripts and
/// remote or push configuration are not followed.
pub fn push_refusal(main_branch: &str, command: &str) -> Option<String> {
    // Line continuations are joined; quotes and subshell marks are dropped.
    let text = command
        .replace("\\\n", " ")
        .replace("$(", " ")
        .replace(['"', '\'', '`', '(', ')'], "");
    text.split([';', '|', '&', '\n', '\r'])
        .flat_map(|simple| pushed(main_branch, simple))
        .find_map(|update| check_update(main_branch, Writer::Agent, &update).err())
        .map(|refused| refused.to_string())
}

/// The updates that the pushes of one simple command may make; a destination that cannot be
/// told counts as the main branch.
fn pushed(main_branch: &str, simple: &str) -> Vec<RefUpdate> {
    let mut words = Vec::new();
    let mut all = simple.split_whitespace();
    while let Some(word) = all.next() {
        if !word.contains(['<', '>']) {
            words.push(word);
        } else if word.ends_with(['<', '>']) {
            all.next();
        }
    }
    let mut updates = Vec::new();
    for (at, word) in words.iter().enumerate() {
        if *word != "git" && !word.ends_with("/git") {
            continue;
        }
        let mut rest = words[at + 1..].iter().copied();
        while let Some(next) = rest.next() {
            if next == "-C" || next == "-c" {
                rest.next();
            } else if !next.starts_with('-') {
                if next == "push" {
                    updates.extend(push_updates(main_branch, &rest.collect::<Vec<_>>()));
                }
                break;
            }
        }
    }
    updates
}

/// The updates of the words after `push`: options, then the remote and the refspecs.
fn push_updates(main_branch: &str, words: &[&str]) -> Vec<RefUpdate> {
    let (mut options, mut names) = (Vec::new(), Vec::new());
    let mut all = words.iter().copied();
    while let Some(word) = all.next() {
        if !word.starts_with('-') {
            names.push(word);
            continue;
        }
        options.push(word);
        if matches!(word, "-o" | "--push-option" | "--receive-pack" | "--exec" | "--repo") {
            all.next();
        }
    }
    let delete = options.iter().any(|o| *o == "--delete" || *o == "-d");
    let update = |reference: &str, kind| RefUpdate {
        reference: reference.to_string(),
        kind,
    };
    let refspecs = names.get(1..).unwrap_or_default();
    let mut updates: Vec<RefUpdate> = refspecs
        .iter()
        .map(|refspec| {
            let plain = refspec.strip_prefix('+');
            let forced = plain.is_some();
            let plain = plain.unwrap_or(refspec);
            let (source, destination) = plain.split_once(':').unwrap_or((plain, plain));
            let kind = if delete || source.is_empty() {
                UpdateKind::Delete
            } else if forced {
                UpdateKind::Force
            } else {
                UpdateKind::Advance
            };
            let unknown = matches!(destination, "" | "HEAD" | "@") || destination.contains('*');
            update(if unknown { main_branch } else { destination }, kind)
        })
        .collect();
    if refspecs.is_empty() || options.iter().any(|o| *o == "--all" || *o == "--mirror") {
        updates.push(update(main_branch, UpdateKind::Advance));
    }
    updates
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const REFUSED: &str = "direct write to the main branch 'main' is refused: merging goes through the Kapel queue";

    #[test]
    fn a_push_that_may_write_main_is_refused() {
        let commands = [
            "git push origin HEAD:main",
            "git push origin +x:refs/heads/main",
            "git push origin :main",
            "git push --delete origin main",
            "git -C d push origin main",
            "git push --all",
            "git push --all origin unit/U-1",
            "git push --mirror origin",
            "git push",
            "git push origin",
            "git push origin HEAD",
            "git push origin :",
            "git push origin refs/heads/*:refs/heads/*",
            "git push origin 2>&1",
            "git push origin > log",
            "cd d && /usr/bin/git -c a=b push origin 'main'",
            "(cd d; git push origin main)",
            "git push origin \\\nmain",
            "git push -o ci.skip origin",
            "git push --receive-pack x origin",
            "git push --push-option=ci.skip origin main",
        ];
        for command in commands {
            assert_eq!(push_refusal("main", command).as_deref(), Some(REFUSED), "{command}");
        }
    }

    #[test]
    fn other_commands_pass() {
        let commands = [
            "git push origin unit/U-1",
            "git push -u origin unit/U-1 2>&1 | tail -n 1",
            "git push -o ci.skip origin unit/U-1",
            "git log main",
        ];
        for command in commands {
            assert_eq!(push_refusal("main", command), None, "{command}");
        }
    }

    fn ask(tool: &str, command: &str) -> Incoming {
        Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: tool.into(),
            input: json!({ "command": command }),
        }
    }

    fn call(event: &str, tool: &str, command: &str) -> Incoming {
        Incoming::HookCallback {
            request_id: "q".into(),
            callback_id: "write_guard".into(),
            input: json!({ "hook_event_name": event, "tool_name": tool, "tool_input": { "command": command } }),
        }
    }

    /// The answer of a wrapped rule that names the message it got.
    fn reached(incoming: &Incoming) -> Option<Answer> {
        Some(Answer::Mcp(json!(format!("{incoming:?}"))))
    }

    #[test]
    fn other_messages_reach_the_wrapped_rule() {
        let mut rule = guard_main("main".into(), Box::new(reached));
        let messages = [
            ask("Write", "git push origin main"),
            ask("Bash", "git push origin unit/U-1"),
            call("PreToolUse", "Write", "git push origin main"),
            call("PreToolUse", "Bash", "git log main"),
            call("PostToolUse", "Bash", "git push origin main"),
            Incoming::Other(Value::Null),
        ];
        for message in messages {
            assert_eq!(rule(&message), reached(&message), "{message:?}");
        }
    }

    #[test]
    fn a_refused_push_is_denied() {
        let mut rule = guard_main("main".into(), Box::new(reached));
        let command = "git push origin main";
        assert_eq!(rule(&ask("Bash", command)), Some(Answer::Deny(REFUSED.into())));
        let answer = rule(&call("PreToolUse", "Bash", command));
        assert_eq!(answer, Some(Answer::HookDeny(REFUSED.into())));
    }
}
