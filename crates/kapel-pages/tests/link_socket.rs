//! The pages backend served over a real socket: a client link reads pages and does owner actions (R-124, R-125, R-134).

use kapel_core::client::CoreLink;
use kapel_core::core::Core;
use kapel_core::server::serve_pages;
use kapel_link::{Action, Link, LinkError, Page, Query, Reply};
use kapel_pages::backend::Backend;
use kapel_pages::live::NoLive;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

type R = Result<(), Box<dyn std::error::Error>>;

fn record(core: &mut Core, kind: &str, data: serde_json::Value) -> R {
    let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": "program"}, "data": data});
    core.record(serde_json::from_value(event)?)?;
    Ok(())
}

#[test]
fn a_client_answers_and_archives_over_the_socket() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-pages-link-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let (journal, socket) = (dir.join("j.jsonl"), dir.join("s.sock"));
    let mut core = Core::open(&journal)?;
    let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
    let package = json!({"version": 1, "elements": [], "docs": []});
    record(
        &mut core,
        "project_registered",
        json!({"card": card, "package": package}),
    )?;
    let item = json!({"id": "i1", "project": "p", "kind": "version_release", "title": "t", "subject": "s", "options": ["a"], "recommended": 0});
    record(&mut core, "inbox_item_added", item)?;
    let stop = Arc::new(AtomicBool::new(false));
    let (flag, path) = (stop.clone(), socket.clone());
    let pages = Box::new(Backend::new(NoLive));
    let server = std::thread::spawn(move || serve_pages(core, &path, flag, Duration::MAX, |_| {}, pages));
    let mut link = CoreLink::new(socket.clone(), Duration::from_secs(5));
    for _ in 0..100 {
        if link.page(&Query::Projects).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(matches!(link.page(&Query::Projects), Ok(Page::Projects(rows)) if rows.len() == 1));
    assert!(matches!(link.page(&Query::Notifications), Ok(Page::Notifications(n)) if n.len() == 1));
    let answer = Action::Answer {
        notification: "inbox/i1".to_string(),
        reply: Reply::Choice {
            index: 0,
            text: "a".to_string(),
        },
    };
    let done = link.act(&answer);
    assert!(done.is_ok(), "{done:?}");
    let archive = Action::ArchiveProject {
        project: "p".to_string(),
    };
    assert!(link.act(&archive).is_ok());
    assert!(matches!(link.page(&Query::Notifications), Ok(Page::Notifications(n)) if n.is_empty()));
    let settings = Query::ProjectSettings {
        project: "p".to_string(),
    };
    assert!(matches!(link.page(&settings), Ok(Page::ProjectSettings(s)) if s.archived));
    assert!(matches!(link.act(&archive), Err(LinkError::Refused { .. })));
    stop.store(true, Ordering::Relaxed);
    server.join().map_err(|_| "server thread panicked")??;
    let journal = std::fs::read_to_string(&journal)?;
    assert!(
        journal.contains("project_archived") && journal.contains("inbox_item_answered"),
        "{journal}"
    );
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
