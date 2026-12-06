//! The project review of the requirements by a reviewer with no tools (R-028, R-109, R-057).

use crate::claudeargs::claude_args;
use kapel_claude::incoming::Incoming;
use kapel_claude::session::{Answer, Session};
use kapel_gate::reviewtask::parse_verdict;
use kapel_model::Role;
use kapel_sessions::{Effort, NewSession, Permissions, SessionRecord, SystemRef};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Reads the turn lines of `session` until its result; gives the text of the result.
async fn result_text(session: &mut Session) -> Result<String, String> {
    while let Some(line) = session.next().await {
        match line.map_err(|e| e.to_string())? {
            Incoming::Result {
                is_error: true,
                subtype,
                ..
            } => return Err(format!("the review ended with {subtype}")),
            Incoming::Result { text, .. } => return Ok(text),
            _ => {}
        }
    }
    Err("the reviewer exited before its answer".into())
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
    let record = SessionRecord::new(new, system, session.into()).map_err(|e| e.to_string())?;
    let args = claude_args(&record, claude, folder, vec!["--tools".into(), String::new()]);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("the review runtime: {e}"))?;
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
        let mut session = Session::start("sh", &args, &[], &[], rule)
            .await
            .map_err(|e| e.to_string())?;
        let ask = format!(
            "Review these project requirements as a strict reviewer: are they clear, complete, consistent and testable?\n\
             {}\n\
             Answer with the first line exactly 'VERDICT: pass' or 'VERDICT: fail', then the reasons.\n\n{requirements}",
            kapel_reqs::assignment::review_conditions()
        );
        let run = async {
            session.send_user_message(&ask).await.map_err(|e| e.to_string())?;
            result_text(&mut session).await
        };
        let text = tokio::time::timeout(timeout, run)
            .await
            .unwrap_or_else(|_| Err("the review timed out".into()));
        drop(session.close().await);
        text
    })?;
    if refused.load(Ordering::Relaxed) {
        return Err("the reviewer asked for a tool".into());
    }
    parse_verdict(&text).ok_or_else(|| "the answer has no verdict on its first line".into())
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
        assert!(unreadable.is_err_and(|e| e.contains("no verdict")));
        assert!(silent.is_err_and(|e| e.contains("timed out")));
        Ok(())
    }

    #[test]
    fn two_reviews_on_a_journal_with_a_review_session_get_their_own_names() -> Result<(), Box<dyn std::error::Error>> {
        use crate::sessionnumbers::next_name;
        use kapel_core::core::Core;
        use kapel_sessions::{SessionRecord, created_event};
        let dir = crate::testdir::TestDir::new("kapel-basereview", "names")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let new = NewSession {
            device: "local".into(),
            folder: "f".into(),
            role: Role::Reviewer,
            model: "m".into(),
            effort: Effort::Low,
            permissions: Permissions::Default,
            started_by: None,
        };
        let system = SystemRef {
            name: "local".into(),
            package_version: "1".into(),
        };
        let record = SessionRecord::new(new, system, "review".into())?;
        let created = created_event(&record, "p").into_event(core.next_seq()?);
        core.append(created)?;
        let first = next_name("review", core.events_after(0));
        let second = next_name("review", core.events_after(0));
        assert!(first.starts_with("review-"), "{first}");
        assert!(second.starts_with("review-"), "{second}");
        assert_ne!(first, second);
        Ok(())
    }
}
