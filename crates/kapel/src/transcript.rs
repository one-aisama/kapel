//! The kept conversations of hosted sessions, held in memory and, with a folder, kept in files (R-125).

use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kapel_claude::{Incoming, Turn};
use kapel_link::{Conversation, ConversationEntry, OpenAsk};

const KEPT_ENTRIES: usize = 500;
const TEXT_CHARS: usize = 20_000;
const CUT_MARK: char = '\u{2026}';

#[derive(Default)]
struct Log {
    entries: VecDeque<ConversationEntry>,
    dropped: u64,
    busy: bool,
    live: bool,
    ask: Option<OpenAsk>,
}

/// The conversations by session number; clones share one map; with a folder every entry is also appended to a file there.
#[derive(Clone, Default)]
pub struct Transcripts {
    logs: Arc<Mutex<HashMap<String, Log>>>,
    folder: Option<PathBuf>,
}

impl Transcripts {
    /// Conversations that are also kept in the folder, one JSON-lines file per session number.
    pub fn in_folder(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: Some(folder.into()),
            ..Self::default()
        }
    }

    /// The file of a session; a number that could leave the folder has none.
    fn file(&self, number: &str) -> Option<PathBuf> {
        let unsafe_number =
            number.is_empty() || number.starts_with('.') || number.contains(['/', '\\']) || number.contains("..");
        let folder = self.folder.as_ref().filter(|_| !unsafe_number)?;
        Some(folder.join(number))
    }

    fn append(&self, number: &str, entry: &ConversationEntry) {
        let (Some(file), Ok(mut line)) = (self.file(number), serde_json::to_string(entry)) else {
            return;
        };
        line.push('\n');
        let _ = file.parent().map(std::fs::create_dir_all);
        let opened = std::fs::OpenOptions::new().create(true).append(true).open(file);
        let _ = opened.and_then(|mut f| f.write_all(line.as_bytes()));
    }

    /// The kept entries of a session as a closed log.
    fn load(&self, number: &str) -> Option<Log> {
        let text = std::fs::read_to_string(self.file(number)?).ok()?;
        let mut entries: VecDeque<ConversationEntry> = text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let dropped = entries.len().saturating_sub(KEPT_ENTRIES);
        entries.drain(..dropped);
        Some(Log {
            entries,
            dropped: dropped as u64,
            ..Log::default()
        })
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Log>> {
        self.logs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, number: &str, change: impl FnOnce(&mut Log)) {
        if let Some(log) = self.lock().get_mut(number) {
            change(log);
        }
    }

    /// A new live log; it starts with the kept entries of the session it resumes.
    pub fn begin(&self, number: &str, resumes: Option<&str>) {
        let mut logs = self.lock();
        let kept = resumes
            .filter(|old| !logs.contains_key(*old))
            .and_then(|old| self.load(old));
        let old = resumes.and_then(|old| logs.get(old)).or(kept.as_ref());
        let log = Log {
            entries: old.map(|log| log.entries.clone()).unwrap_or_default(),
            live: true,
            ..Log::default()
        };
        logs.insert(number.to_string(), log);
    }

    pub fn push(&self, number: &str, mut entry: ConversationEntry) {
        let text = match &mut entry {
            ConversationEntry::Owner { text }
            | ConversationEntry::Model { text }
            | ConversationEntry::Note { text } => text,
            ConversationEntry::Tool { line, .. } => line,
        };
        // The mark takes the last kept place, so a cut text stays within the limit.
        let mut tail = text.char_indices().skip(TEXT_CHARS - 1);
        if let (Some((end, _)), Some(_)) = (tail.next(), tail.next()) {
            text.truncate(end);
            text.push(CUT_MARK);
        }
        self.append(number, &entry);
        self.change(number, |log| {
            log.entries.push_back(entry);
            if log.entries.len() > KEPT_ENTRIES {
                log.entries.pop_front();
                log.dropped += 1;
            }
        });
    }

    /// Takes what one stream line of the session adds to its conversation.
    pub fn line(&self, number: &str, line: &Incoming) {
        match line {
            Incoming::Turn(Turn::Message {
                role,
                text,
                tool_uses,
                tool_lines,
                parent_tool_use_id: None,
            }) if role == "assistant" => {
                let said: Vec<&str> = text
                    .iter()
                    .map(String::as_str)
                    .filter(|t| !t.trim().is_empty())
                    .collect();
                if !said.is_empty() {
                    let text = said.join("\n");
                    self.push(number, ConversationEntry::Model { text });
                }
                for ((name, _), line) in tool_uses.iter().zip(tool_lines) {
                    let (name, line) = (name.clone(), line.clone());
                    self.push(number, ConversationEntry::Tool { name, line });
                }
            }
            Incoming::Result { subtype, is_error, .. } => {
                self.change(number, |log| log.busy = false);
                if *is_error {
                    let text = subtype.clone();
                    self.push(number, ConversationEntry::Note { text });
                }
            }
            _ => {}
        }
    }

    pub fn set_busy(&self, number: &str) {
        self.change(number, |log| log.busy = true);
    }

    pub fn set_ask(&self, number: &str, ask: Option<OpenAsk>) {
        self.change(number, |log| log.ask = ask);
    }

    pub fn end(&self, number: &str) {
        self.change(number, |log| {
            log.live = false;
            log.busy = false;
            log.ask = None;
        });
    }

    /// All kept entries; whether the session takes a message and what continues it is left to the caller.
    pub fn get(&self, number: &str) -> Option<Conversation> {
        let logs = self.lock();
        let loaded;
        let log = match logs.get(number) {
            Some(log) => log,
            None => {
                loaded = self.load(number)?;
                &loaded
            }
        };
        Some(Conversation {
            session: number.to_string(),
            entries: log.entries.iter().cloned().collect(),
            first: log.dropped,
            total: log.dropped + log.entries.len() as u64,
            open: false,
            busy: log.busy,
            ask: log.ask.clone(),
            continued_as: None,
        })
    }

    pub fn live(&self, number: &str) -> bool {
        self.lock().get(number).is_some_and(|log| log.live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(parent: Option<&str>) -> Incoming {
        Incoming::Turn(Turn::Message {
            role: "assistant".into(),
            text: vec!["a".into(), " ".into(), "b".into()],
            tool_uses: vec![("Bash".into(), "t1".into())],
            tool_lines: vec!["ls".into()],
            parent_tool_use_id: parent.map(String::from),
        })
    }

    fn note(text: &str) -> ConversationEntry {
        ConversationEntry::Note { text: text.into() }
    }

    fn entries(logs: &Transcripts, number: &str) -> Vec<ConversationEntry> {
        logs.get(number).map(|page| page.entries).unwrap_or_default()
    }

    #[test]
    fn assistant_text_and_tool_calls_become_entries_and_a_subagent_message_none() {
        let logs = Transcripts::default();
        logs.begin("1", None);
        logs.line("1", &said(None));
        logs.line("1", &said(Some("t0")));
        let model = ConversationEntry::Model { text: "a\nb".into() };
        let (name, line) = ("Bash".into(), "ls".into());
        assert_eq!(entries(&logs, "1"), [model, ConversationEntry::Tool { name, line }]);
    }

    #[test]
    fn the_limit_drops_the_oldest_and_moves_first() {
        let logs = Transcripts::default();
        logs.begin("1", None);
        for n in 0..KEPT_ENTRIES + 2 {
            logs.push("1", note(&n.to_string()));
        }
        let page = logs.get("1");
        let seen = page.map(|p| (p.first, p.total, p.entries.len(), p.entries.first().cloned()));
        assert_eq!(seen, Some((2, 502, 500, Some(note("2")))));
    }

    #[test]
    fn a_cut_text_ends_with_the_mark_and_a_text_of_the_limit_is_unchanged() {
        let logs = Transcripts::default();
        logs.begin("1", None);
        let full = "\u{e9}".repeat(TEXT_CHARS);
        logs.push("1", note(&full));
        logs.push("1", note(&format!("{full}tail")));
        let cut = format!("{}{CUT_MARK}", "\u{e9}".repeat(TEXT_CHARS - 1));
        assert_eq!(cut.chars().count(), TEXT_CHARS);
        assert_eq!(entries(&logs, "1"), [note(&full), note(&cut)]);
    }

    #[test]
    fn a_resumed_log_starts_with_the_old_entries() {
        let logs = Transcripts::default();
        logs.begin("1", None);
        logs.push("1", note("old"));
        logs.end("1");
        logs.begin("2", Some("1"));
        assert_eq!(entries(&logs, "2"), [note("old")]);
        assert!(logs.live("2") && !logs.live("1"));
    }

    #[test]
    fn kept_entries_are_read_by_a_fresh_transcripts_and_a_slash_number_is_refused() {
        let dir = std::env::temp_dir().join(format!("kapel-transcript-{}", std::process::id()));
        let logs = Transcripts::in_folder(dir.join("kept"));
        logs.begin("7", None);
        logs.push("7", note("one"));
        logs.push("7", note("two"));
        logs.begin("../x", None);
        logs.push("../x", note("bad"));
        logs.push("a/b", note("bad"));
        let fresh = Transcripts::in_folder(dir.join("kept"));
        let page = fresh.get("7");
        assert_eq!(
            page.map(|p| (p.entries, p.busy)),
            Some((vec![note("one"), note("two")], false))
        );
        assert!(!fresh.live("7") && fresh.get("../x").is_none() && fresh.get("a/b").is_none());
        assert!(!dir.join("x").exists() && !dir.join("kept").join("a").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
