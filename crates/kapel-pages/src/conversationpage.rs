//! The conversation page of a session: a window of its kept entries and the session that continues it (R-125).

use crate::live::Live;
use kapel_core::pages::Refusal;
use kapel_journal::Recorded;
use kapel_link::Conversation;
use kapel_sessions::registry::Registry;

/// The most entries one page returns.
const MOST: u32 = 500;

/// The last `limit` entries of `session` before the position `before`, or before the end.
pub fn page(
    events: &[Recorded],
    live: &mut impl Live,
    session: &str,
    before: Option<u64>,
    limit: u32,
) -> Result<Conversation, Refusal> {
    let registry = Registry::from_events(events);
    if registry.get(session).is_none() {
        return Err(Refusal::Refused(format!("no session {session}")));
    }
    let all = live.conversation(session).unwrap_or_else(|| Conversation {
        session: session.to_string(),
        entries: Vec::new(),
        first: 0,
        total: 0,
        open: false,
        busy: false,
        ask: None,
        continued_as: None,
    });
    let end = before.unwrap_or(all.total).min(all.total).max(all.first);
    let start = end.saturating_sub(u64::from(limit.clamp(1, MOST))).max(all.first);
    let count = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
    let kept = all.entries.into_iter().skip(count(start - all.first));
    let resumed = |number: &Option<String>| number.as_deref() == Some(session);
    let later = registry.list().into_iter().rfind(|e| resumed(&e.record.resumes));
    Ok(Conversation {
        entries: kept.take(count(end - start)).collect(),
        first: start,
        continued_as: later.map(|e| e.record.number.clone()),
        ..all
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use kapel_core::core::Core;
    use kapel_link::{ConversationEntry, Page, Query};
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    fn note(position: u64) -> ConversationEntry {
        ConversationEntry::Note {
            text: position.to_string(),
        }
    }

    /// Keeps five entries of every session.
    struct Five;

    impl Live for Five {
        fn conversation(&mut self, session: &str) -> Option<Conversation> {
            Some(Conversation {
                session: session.to_string(),
                entries: (0..5).map(note).collect(),
                first: 0,
                total: 5,
                open: true,
                busy: false,
                ask: None,
                continued_as: None,
            })
        }
    }

    fn created(core: &mut Core, number: &str, resumes: Option<&str>) -> R {
        let data = json!({
            "number": number, "device": "d", "folder": "f", "role": "executor", "model": "m",
            "effort": "low", "permissions": "default", "variant": "executor",
            "system": {"name": "web", "package_version": "1"}, "resumes": resumes,
        });
        let who = json!({"role": "executor", "session": number});
        let event = json!({"seq": 0, "kind": "session_created", "project": "p", "who": who, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn the_conversation_query_pages_back_and_names_the_resuming_session() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-conversation-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        created(&mut core, "1", None)?;
        let mut backend = Backend::new(Five);
        let mut ask = |core: &Core, session: &str, before, limit| {
            let session = session.to_string();
            backend.page_at(core, &Query::Conversation { session, before, limit }, 0)
        };
        for (before, limit, first, end) in [
            (None, 2, 3, 5),
            (Some(3), 2, 1, 3),
            (Some(1), 2, 0, 1),
            (Some(9), 0, 4, 5),
            (None, 900, 0, 5),
        ] {
            let Ok(Page::Conversation(got)) = ask(&core, "1", before, limit) else {
                return Err("no conversation".into());
            };
            assert_eq!((got.first, got.total, got.continued_as), (first, 5, None));
            assert_eq!(got.entries, (first..end).map(note).collect::<Vec<_>>());
        }
        let unknown = ask(&core, "7", None, 2);
        assert_eq!(unknown, Err(Refusal::Refused("no session 7".to_string())));
        created(&mut core, "2", Some("1"))?;
        created(&mut core, "10", Some("1"))?;
        let Ok(Page::Conversation(got)) = ask(&core, "1", None, 2) else {
            return Err("no conversation".into());
        };
        assert_eq!(got.continued_as.as_deref(), Some("10"));
        let silent = page(core.events_after(0), &mut crate::live::NoLive, "2", Some(4), 2);
        let silent = silent.map_err(|e| format!("{e:?}"))?;
        assert_eq!((silent.total, silent.open, silent.entries), (0, false, Vec::new()));
        Ok(())
    }
}
