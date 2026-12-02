//! CoreLink over a real socket: pages, actions and each kind of link error (R-010, R-125).

use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_core::pages::{NoPages, Pages, Refusal};
use kapel_core::server::serve_pages;
use kapel_link::{Action, Done, Link, LinkError, Page, Query};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(10);

/// Serves an empty projects page and does every action but a withdrawal.
struct StandIn;

impl Pages for StandIn {
    fn page(&mut self, _core: &mut Core, _query: &Query) -> Result<Page, Refusal> {
        Ok(Page::Projects(Vec::new()))
    }

    fn act(&mut self, _core: &mut Core, action: &Action) -> Result<Done, Refusal> {
        match action {
            Action::WithdrawDevice { .. } => Err(Refusal::Refused("no".to_string())),
            _ => Ok(Done { seq: Some(7) }),
        }
    }
}

/// Runs `calls` against a server with `pages` on a fresh journal in `dir`, then stops the server.
fn served<T>(dir: &Path, pages: Box<dyn Pages>, calls: impl FnOnce(&mut CoreLink) -> T) -> R<T> {
    std::fs::create_dir_all(dir)?;
    let socket = dir.join("s.sock");
    let core = Core::open(&dir.join("j.jsonl"))?;
    let stop = Arc::new(AtomicBool::new(false));
    let (s, t) = (socket.clone(), stop.clone());
    let server = std::thread::spawn(move || serve_pages(core, &s, t, Duration::MAX, |_| {}, pages));
    let mut link = CoreLink::new(socket, WAIT);
    let started = Instant::now();
    while matches!(link.page(&Query::Projects), Err(LinkError::Transport { .. })) && started.elapsed() < WAIT {
        sleep(Duration::from_millis(10));
    }
    let out = calls(&mut link);
    stop.store(true, Ordering::Relaxed);
    server.join().map_err(|_| "server panicked")??;
    std::fs::remove_dir_all(dir)?;
    Ok(out)
}

#[test]
fn the_link_maps_each_reply_of_the_core() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-core-{}-core-link", std::process::id()));
    let archive = Action::ArchiveProject { project: "p".into() };
    let withdraw = Action::WithdrawDevice { device: "d".into() };
    let (page, done, refused) = served(&dir, Box::new(StandIn), |link| {
        (link.page(&Query::Projects), link.act(&archive), link.act(&withdraw))
    })?;
    assert_eq!(page, Ok(Page::Projects(Vec::new())));
    assert_eq!(done, Ok(Done { seq: Some(7) }));
    assert_eq!(refused, Err(LinkError::Refused { reason: "no".into() }));

    let unavailable = served(&dir, Box::new(NoPages), |link| link.page(&Query::Projects))?;
    assert!(
        matches!(unavailable, Err(LinkError::Unavailable { .. })),
        "{unavailable:?}"
    );

    let gone = CoreLink::new(dir.join("s.sock"), WAIT).page(&Query::Projects);
    assert!(matches!(gone, Err(LinkError::Transport { .. })), "{gone:?}");
    Ok(())
}
