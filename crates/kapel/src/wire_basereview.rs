//! The project review of the requirements by a reviewer with no tools (R-028, R-109, R-057).

use crate::claudeargs::claude_flags;
use kapel_claude::incoming::Incoming;
use kapel_claude::session::{Answer, Session};
use kapel_gate::reviewtask::parse_verdict;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_project::card::ProjectKind;
use kapel_project::registry::registry;
use kapel_reqs::recovered::{check, parse};
use kapel_sessions::{Effort, NewEvent, NewSession, Permissions, SessionRecord, SystemRef, created_event};
use kapel_wire::word::words_from_events;
use kapel_word::{Verdict, WordKind};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// What every error of the reviewer run starts with: the reviewer failed, not the requirements.
pub const REVIEWER_FAILED: &str = "the reviewer could not give a verdict: ";

/// For a project of kind Existing: the recovered requirements file must be sound and the owner must have
/// said a view word on it that is not No; other projects pass (R-111).
pub fn recovered_view_word(events: &[Recorded], project: &str, repo: &Path) -> Result<(), String> {
    let existing = registry(events)
        .iter()
        .any(|found| found.card.name == project && found.card.kind == ProjectKind::Existing);
    if !existing {
        return Ok(());
    }
    let text = std::fs::read_to_string(repo.join(".kapel/recovered.toml"))
        .map_err(|error| format!("the recovered requirements .kapel/recovered.toml: {error}"))?;
    let problems = check(&parse(&text)?);
    if !problems.is_empty() {
        return Err(format!(
            "the recovered requirements have problems: {}",
            problems.join("; ")
        ));
    }
    let target = format!("recovered@{:x}", Sha256::digest(&text));
    let said = words_from_events(events)
        .into_iter()
        .rev()
        .find(|word| word.kind == WordKind::View && word.subject.project == project && word.subject.target == target);
    match said {
        Some(word) if word.verdict != Some(Verdict::No) => Ok(()),
        _ => Err(format!("no word of the owner on the recovered view {target}")),
    }
}

/// Reads the turn lines of `session` until its result; gives the text of the result.
async fn result_text(session: &mut Session) -> Result<String, String> {
    while let Some(line) = session.next().await {
        match line.map_err(|e| format!("{REVIEWER_FAILED}{e}"))? {
            Incoming::Result {
                is_error: true,
                subtype,
                ..
            } => return Err(format!("{REVIEWER_FAILED}the review ended with {subtype}")),
            Incoming::Result { text, .. } => return Ok(text),
            _ => {}
        }
    }
    Err(format!("{REVIEWER_FAILED}the reviewer exited before its answer"))
}

/// The record of a review session `session`: a reviewer with default permissions in `folder`.
pub fn review_record(folder: &Path, session: &str, model: &str, effort: Effort) -> Result<SessionRecord, String> {
    let new = NewSession {
        device: "local".into(),
        folder: folder.to_string_lossy().into_owned(),
        role: Role::Reviewer,
        model: model.into(),
        effort,
        permissions: Permissions::Default,
        started_by: None,
    };
    let system = SystemRef {
        name: "local".into(),
        package_version: "1".into(),
    };
    SessionRecord::new(new, system, session.into()).map_err(|e| e.to_string())
}

/// Like `review_requirements`, and pushes the journal events of the review session onto `journal`:
/// its creation first, its end after the result, also when the run failed or timed out.
#[allow(clippy::too_many_arguments, reason = "each is one input of the review")]
pub fn review_journaled(
    claude: &str,
    folder: &Path,
    session: &str,
    project: &str,
    (model, effort): (&str, Effort),
    requirements: &str,
    timeout: Duration,
    journal: &mut Vec<NewEvent>,
) -> Result<(bool, String), String> {
    let record = review_record(folder, session, model, effort)?;
    let created = created_event(&record, project);
    let later = |kind: &str, data| NewEvent {
        kind: kind.into(),
        data,
        ..created.clone()
    };
    let ended = |data| later("session_result", data);
    journal.push(created.clone());
    let done = review_requirements(claude, folder, session, model, effort, requirements, timeout);
    journal.push(later("session_init", json!({"session": session, "is_error": false})));
    journal.push(match &done {
        Ok((passed, text)) => ended(json!({"session": session, "is_error": false, "passed": passed, "result": text})),
        Err(error) => ended(json!({"session": session, "is_error": true, "result": error})),
    });
    done
}

/// Asks a fresh reviewer with no tool to judge `requirements`; gives (passed, reasons).
/// No readable verdict, a permission request, an exit or a timeout is an error, never a pass.
pub fn review_requirements(
    claude: &str,
    folder: &Path,
    session: &str,
    model: &str,
    effort: Effort,
    requirements: &str,
    timeout: Duration,
) -> Result<(bool, String), String> {
    let record = review_record(folder, session, model, effort)?;
    let args = claude_flags(&record, vec!["--tools".into(), String::new()]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("{REVIEWER_FAILED}the review runtime: {e}"))?;
    let refused = Arc::new(AtomicBool::new(false));
    let flag = refused.clone();
    let rule = Box::new(move |request: &Incoming| match request {
        Incoming::CanUseTool { .. } => {
            flag.store(true, Ordering::Relaxed);
            Some(Answer::Deny("the reviewer has no tools".into()))
        }
        _ => None,
    });
    let text = runtime.block_on(async {
        let mut session = Session::start_in(claude, &args, &[], &[], rule, Some(folder))
            .await
            .map_err(|e| format!("{REVIEWER_FAILED}{e}"))?;
        let ask = format!(
            "Review these project requirements.\n\
             {}\n\
             Judge the requirements as written. Point only at an unclear, contradictory or untestable statement, or at something that is more complex than needed now. \
             Never ask for new features, new cases, new limits or more detail than the requirements need. \
             Raise a point only when a builder could not build the requirement as it stands.\n\
             Answer with the first line exactly 'VERDICT: pass' or 'VERDICT: fail', then the reasons (at most five, each naming its requirement id).\n\n{requirements}",
            kapel_reqs::assignment::review_conditions()
        );
        let run = async {
            session
                .send_user_message(&ask)
                .await
                .map_err(|e| format!("{REVIEWER_FAILED}{e}"))?;
            result_text(&mut session).await
        };
        let text = tokio::time::timeout(timeout, run)
            .await
            .unwrap_or_else(|_| Err(format!("{REVIEWER_FAILED}the review timed out")));
        drop(session.close().await);
        text
    })?;
    if refused.load(Ordering::Relaxed) {
        return Err(format!("{REVIEWER_FAILED}the reviewer asked for a tool"));
    }
    parse_verdict(&text).ok_or_else(|| format!("{REVIEWER_FAILED}the answer has no verdict on its first line"))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in claude: answers each user message with `$ANSWER` and tells whether it saw `--tools ""`.
    fn script(answer: &str) -> String {
        format!(
            r#"#!/bin/sh
prev=x; tools=no
for a in "$@"; do [ "$prev" = --tools ] && [ -z "$a" ] && tools=yes; prev=$a; done
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    printf '%s\n' "$line" > "$0.seen"
    answer='{answer}'$tools
    printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s","model":"m","capabilities":[]}}'
    printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}}'
done
"#
        )
    }

    fn review(dir: &Path, name: &str, body: &str, text: &str, timeout: Duration) -> Result<(bool, String), String> {
        let path = dir.join(name);
        std::fs::write(&path, body).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        review_requirements(&path.to_string_lossy(), dir, "review", "m", Effort::Low, text, timeout)
    }

    #[test]
    fn the_user_message_carries_the_review_conditions() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-basereview-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let done = review(
            &dir,
            "seen",
            &script(r"VERDICT: pass\nTOOLS="),
            "R-001 a",
            Duration::from_secs(10),
        );
        let seen = std::fs::read_to_string(dir.join("seen.seen")).map_err(|e| e.to_string());
        drop(std::fs::remove_dir_all(&dir));
        assert!(done.is_ok(), "{done:?}");
        let seen = seen?;
        assert!(seen.contains("Is it more complex than needed now?"), "{seen}");
        assert!(seen.contains("Do not touch style."), "{seen}");
        assert!(
            seen.contains(
                "Never ask for new features, new cases, new limits or more detail than the requirements need."
            ),
            "{seen}"
        );
        assert!(!seen.to_lowercase().contains("strict"), "{seen}");
        Ok(())
    }

    #[test]
    fn the_verdict_is_read_and_everything_else_is_an_error() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-basereview-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let long = Duration::from_secs(10);
        let tools = |passed: bool, rest: &str| Ok((passed, rest.to_string()));
        let answered = [
            ("pass", r"VERDICT: pass\nTOOLS=", tools(true, "TOOLS=yes")),
            ("fail", r"VERDICT: fail\nTOOLS=", tools(false, "TOOLS=yes")),
        ];
        for (name, answer, expected) in answered {
            assert_eq!(review(&dir, name, &script(answer), "R-001 a", long), expected, "{name}");
        }
        let unreadable = review(&dir, "unreadable", &script("maybe"), "R-001 a", long);
        let silent = review(
            &dir,
            "silent",
            "#!/bin/sh\nexec sleep 30\n",
            &"x".repeat(200_000),
            Duration::from_millis(300),
        );
        drop(std::fs::remove_dir_all(&dir));
        assert!(unreadable.is_err_and(|e| e.starts_with(REVIEWER_FAILED) && e.contains("no verdict")));
        assert!(silent.is_err_and(|e| e.starts_with(REVIEWER_FAILED) && e.contains("timed out")));
        Ok(())
    }
}
