//! A failed send of the owner's answer keeps the request open (R-139).

// The only test of this binary: no other test thread spawns a process that could hold a copy of the input pipe.

use std::time::Duration;

use kapel_claude::Incoming;
use kapel_claude::session::Session;
use kapel_sessions::{OpenAnswerError, OpenRequests, OwnerReply, answer_open};
use tokio::time::timeout;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const LIMIT: Duration = Duration::from_secs(5);

async fn next(session: &mut Session) -> R<Incoming> {
    Ok(timeout(LIMIT, session.next()).await?.ok_or("closed")??)
}

#[tokio::test]
async fn a_failed_send_keeps_the_request_open() -> R {
    // The built `examples/fake_asking.rs`: test binaries lie in `deps`, the examples next to that folder.
    let test = std::env::current_exe()?;
    let build = test.parent().and_then(|deps| deps.parent()).ok_or("no build folder")?;
    let name = format!("fake_asking{}", std::env::consts::EXE_SUFFIX);
    let program = build.join("examples").join(name);
    let program = program.to_str().ok_or("path is not UTF-8")?;
    let args = ["Bash".to_string(), "closed".to_string()];
    let rule = Box::new(|_: &Incoming| None);
    let mut session = timeout(LIMIT, Session::start(program, &args, &[], &[], rule)).await??;
    assert!(matches!(next(&mut session).await?, Incoming::Init { .. }));
    // The request comes only after the process closed its input: the send below cannot succeed.
    let asked = next(&mut session).await?;
    let mut open = OpenRequests::default();
    assert!(open.hold("S-1", &asked));

    let reply = OwnerReply::Allow;
    let failed = timeout(LIMIT, answer_open(&mut open, "S-1", &reply, &mut session)).await?;
    assert!(matches!(failed, Err(OpenAnswerError::Session(_))), "{failed:?}");
    assert_eq!(open.oldest("S-1"), Some(&asked));

    timeout(LIMIT, session.close()).await??;
    Ok(())
}
