//! The owner's answer to an open request over a real session with a stand-in harness (R-139).

use std::path::PathBuf;
use std::time::Duration;

use kapel_claude::session::Session;
use kapel_claude::{Incoming, outgoing, parse_line};
use kapel_sessions::{OpenAnswerError, OpenRequests, OwnerReply, QUESTION_TOOL, ReplyError, answer_open};
use serde_json::json;
use tokio::time::timeout;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const LIMIT: Duration = Duration::from_secs(5);

/// The built `examples/fake_asking.rs`: test binaries lie in `deps`, the examples next to that folder.
fn fake_asking() -> R<PathBuf> {
    let test = std::env::current_exe()?;
    let build = test.parent().and_then(|deps| deps.parent());
    let name = format!("fake_asking{}", std::env::consts::EXE_SUFFIX);
    Ok(build.ok_or("no build folder")?.join("examples").join(name))
}

async fn next(session: &mut Session) -> R<Incoming> {
    Ok(timeout(LIMIT, session.next()).await?.ok_or("closed")??)
}

/// A session of the harness with these arguments, with its request held for `S-1` and left unanswered.
async fn held(args: &[&str]) -> R<(Session, OpenRequests, Incoming)> {
    let program = fake_asking()?;
    let program = program.to_str().ok_or("path is not UTF-8")?;
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let rule = Box::new(|_: &Incoming| None);
    let mut session = timeout(LIMIT, Session::start(program, &args, &[], &[], rule)).await??;
    assert!(matches!(next(&mut session).await?, Incoming::Init { .. }));
    let asked = next(&mut session).await?;
    let mut open = OpenRequests::default();
    assert!(open.hold("S-1", &asked));
    Ok((session, open, asked))
}

/// A held session whose harness asks to use this tool and stays, past the echo of initialize.
async fn asking(tool: &str) -> R<(Session, OpenRequests, Incoming)> {
    let (mut session, open, asked) = held(&[tool]).await?;
    let Incoming::Other(initialize) = next(&mut session).await? else {
        return Err("no echo of initialize".into());
    };
    assert_eq!(initialize["request"]["subtype"], "initialize");
    Ok((session, open, asked))
}

async fn answer(open: &mut OpenRequests, number: &str, reply: &OwnerReply, session: &mut Session) -> R<()> {
    Ok(timeout(LIMIT, answer_open(open, number, reply, session)).await??)
}

fn no_open_request(got: R) -> bool {
    got.is_err_and(|e| {
        matches!(
            e.downcast_ref(),
            Some(OpenAnswerError::Reply(ReplyError::NoOpenRequest))
        )
    })
}

#[tokio::test]
async fn allow_reaches_the_process_and_closes_the_request() -> R {
    let (mut session, mut open, asked) = asking("Bash").await?;
    let unknown = answer(&mut open, "S-2", &OwnerReply::Allow, &mut session).await;
    assert!(no_open_request(unknown));

    let text = OwnerReply::Text("yes".into());
    let refused = timeout(LIMIT, answer_open(&mut open, "S-1", &text, &mut session)).await?;
    assert!(matches!(refused, Err(OpenAnswerError::Reply(ReplyError::NotAQuestion))));
    assert_eq!(open.oldest("S-1"), Some(&asked));

    answer(&mut open, "S-1", &OwnerReply::Allow, &mut session).await?;
    // The first line after initialize: the refused calls sent nothing.
    let want = outgoing::allow_tool("q1", &json!({"command":"ls"}));
    assert_eq!(next(&mut session).await?, parse_line(&want)?);
    assert_eq!(open.oldest("S-1"), None);
    let second = answer(&mut open, "S-1", &OwnerReply::Allow, &mut session).await;
    assert!(no_open_request(second));

    timeout(LIMIT, session.close()).await??;
    Ok(())
}

#[tokio::test]
async fn a_failed_send_keeps_the_request_open() -> R {
    let (mut session, mut open, asked) = held(&["Bash", "exit"]).await?;
    // None: the process is gone.
    assert!(timeout(LIMIT, session.next()).await?.is_none());

    let reply = OwnerReply::Allow;
    let failed = timeout(LIMIT, answer_open(&mut open, "S-1", &reply, &mut session)).await?;
    assert!(matches!(failed, Err(OpenAnswerError::Session(_))), "{failed:?}");
    assert_eq!(open.oldest("S-1"), Some(&asked));
    Ok(())
}

#[tokio::test]
async fn a_text_answers_a_question_at_the_process() -> R {
    let (mut session, mut open, _) = asking(QUESTION_TOOL).await?;
    let text = OwnerReply::Text("blue".into());
    answer(&mut open, "S-1", &text, &mut session).await?;
    let want = outgoing::deny_tool("q1", "The owner's answer to your question: blue");
    assert_eq!(next(&mut session).await?, parse_line(&want)?);
    assert_eq!(open.oldest("S-1"), None);

    timeout(LIMIT, session.close()).await??;
    Ok(())
}
