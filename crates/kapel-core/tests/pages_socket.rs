//! The pages hook is served over the socket: a client reads a page and takes an owner action (R-010, R-125).

use kapel_core::core::Core;
use kapel_core::pages::{Pages, Refusal};
use kapel_core::protocol::{Request, Response};
use kapel_core::server::{request, serve_pages};
use kapel_link::{Action, Done, Page, Query};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(10);

/// Serves an empty projects page; every action is recorded as an owner command.
struct StandIn;

impl Pages for StandIn {
    fn page(&mut self, _core: &mut Core, _query: &Query) -> Result<Page, Refusal> {
        Ok(Page::Projects(Vec::new()))
    }

    fn act(&mut self, core: &mut Core, _action: &Action) -> Result<Done, Refusal> {
        let recorded = core
            .record_owner_command("archive_project", &serde_json::json!({}))
            .map_err(|e| Refusal::Refused(e.to_string()))?;
        Ok(Done {
            seq: Some(recorded.event().seq),
        })
    }
}

/// The reply to `sent` that follows the hello.
fn reply(socket: &std::path::Path, sent: &Request) -> R<Response> {
    let started = Instant::now();
    let lines = loop {
        match request(socket, &serde_json::to_string(sent)?, WAIT) {
            Ok(lines) => break lines,
            Err(e) if started.elapsed() > WAIT => return Err(e.into()),
            Err(_) => sleep(Duration::from_millis(10)),
        }
    };
    assert_eq!(lines.len(), 2, "{lines:?}");
    Ok(serde_json::from_str(&lines[1])?)
}

#[test]
fn a_client_gets_a_page_and_its_action_is_journaled() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-core-{}-pages-socket", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let core = Core::open(&journal)?;
    let stop = Arc::new(AtomicBool::new(false));
    let (s, t) = (socket.clone(), stop.clone());
    let server = std::thread::spawn(move || serve_pages(core, &s, t, Duration::MAX, |_| {}, Box::new(StandIn)));

    let page = reply(&socket, &Request::Page { query: Query::Projects });
    let action = Action::ArchiveProject { project: "p".into() };
    let done = reply(&socket, &Request::Act { action });
    stop.store(true, Ordering::Relaxed);
    server.join().map_err(|_| "server panicked")??;

    let projects = Box::new(Page::Projects(Vec::new()));
    assert_eq!(page?, Response::Page { page: projects });
    let done = done?;
    let Response::Done { seq: Some(seq) } = done else {
        return Err(format!("not done: {done:?}").into());
    };
    let core = Core::open(&journal)?;
    let recorded = core.events_after(0).iter().find(|r| r.event().seq == seq);
    assert_eq!(recorded.map(|r| r.event().kind.as_str()), Some("owner_command"));
    drop(core);
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
