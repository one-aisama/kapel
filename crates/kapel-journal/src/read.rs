//! Journal reading: all events in order; a truncated last line is skipped.

use crate::chain;
use crate::event::{Recorded, parse_stored};
use std::path::Path;

/// Journal read failure.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("journal I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupt journal line {line}: {reason}")]
    Corrupt { line: usize, reason: String },
    #[error("journal chain broken at line {line}: record before it was changed, removed or inserted")]
    Chain { line: usize },
}

/// Result of reading: events in file order and whether a torn last line was skipped.
#[derive(Debug)]
pub struct ReadOutcome {
    pub events: Vec<Recorded>,
    /// The last line had no newline and could not be parsed (power loss while writing).
    pub torn_tail: bool,
}

pub(crate) fn parse_line(bytes: &[u8]) -> Result<(String, Recorded), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let (prev, rest) = chain::detach(text)?;
    Ok((prev, parse_stored(&rest).map_err(|e| e.to_string())?))
}

/// Reads every event. A torn last line (no newline, unparsable) is skipped and flagged;
/// any other unparsable line is an error with its 1-based number. Each line must carry the
/// fingerprint of the line before it; the first line whose fingerprint differs is `Chain`.
pub fn read_all(path: &Path) -> Result<ReadOutcome, ReadError> {
    let data = std::fs::read(path)?;
    let ends_with_newline = data.last() == Some(&b'\n');
    let body = data.strip_suffix(b"\n").unwrap_or(&data);
    let mut out = ReadOutcome {
        events: Vec::new(),
        torn_tail: false,
    };
    if data.is_empty() {
        return Ok(out);
    }
    let lines: Vec<&[u8]> = body.split(|b| *b == b'\n').collect();
    let last = lines.len();
    let mut expected = chain::GENESIS.to_owned();
    for (i, bytes) in lines.into_iter().enumerate() {
        match parse_line(bytes) {
            Ok((prev, _)) if prev != expected => return Err(ReadError::Chain { line: i + 1 }),
            Ok((_, rec)) => {
                expected = chain::fingerprint(bytes);
                out.events.push(rec);
            }
            Err(_) if i + 1 == last && !ends_with_newline => out.torn_tail = true,
            Err(reason) => return Err(ReadError::Corrupt { line: i + 1, reason }),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::Event;
    use crate::write::Journal;

    fn ev(seq: u64) -> Event {
        let v = serde_json::json!({"seq": seq, "kind": "k", "project": "kapel", "who": {"role": "program"}});
        serde_json::from_value(v).unwrap()
    }

    fn file(name: &str) -> (crate::testdir::TestDir, std::path::PathBuf) {
        let dir = crate::testdir::TestDir::new("read", name);
        let path = dir.join("j.jsonl");
        (dir, path)
    }

    fn written(path: &Path, n: u64) -> String {
        let mut j = Journal::open(path).unwrap();
        for s in 1..=n {
            j.append(ev(s)).unwrap();
        }
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn whole_file_reads_in_order() {
        let (_dir, p) = file("whole");
        written(&p, 3);
        let out = read_all(&p).unwrap();
        let seqs: Vec<u64> = out.events.iter().map(|r| r.event().seq).collect();
        assert_eq!(seqs, [1, 2, 3]);
        assert!(!out.torn_tail);
    }

    #[test]
    fn empty_file_is_no_events() {
        let (_dir, p) = file("empty");
        std::fs::write(&p, "").unwrap();
        let out = read_all(&p).unwrap();
        assert!(out.events.is_empty() && !out.torn_tail);
    }

    #[test]
    fn torn_last_line_is_skipped_and_reported() {
        let (_dir, p) = file("torn");
        let text = written(&p, 2);
        std::fs::write(&p, format!("{text}{{\"at_ms\":5,\"seq\":3,\"ki")).unwrap();
        let out = read_all(&p).unwrap();
        assert_eq!(out.events.len(), 2);
        assert!(out.torn_tail);
    }

    #[test]
    fn corrupt_middle_line_is_error_with_number() {
        let (_dir, p) = file("mid");
        let text = written(&p, 3);
        let mut lines: Vec<&str> = text.lines().collect();
        lines[1] = "{broken";
        std::fs::write(&p, lines.join("\n") + "\n").unwrap();
        assert!(matches!(read_all(&p), Err(ReadError::Corrupt { line: 2, .. })));
    }

    #[test]
    fn corrupt_last_line_with_newline_is_error() {
        let (_dir, p) = file("lastnl");
        let text = written(&p, 1);
        std::fs::write(&p, format!("{text}garbage\n")).unwrap();
        assert!(matches!(read_all(&p), Err(ReadError::Corrupt { line: 2, .. })));
    }

    fn rewrite(p: &Path, f: impl FnOnce(&mut Vec<String>)) {
        let text = std::fs::read_to_string(p).unwrap();
        let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
        f(&mut lines);
        std::fs::write(p, lines.join("\n") + "\n").unwrap();
    }

    #[test]
    fn one_letter_changed_in_the_middle_is_found() {
        let (_dir, p) = file("edit");
        written(&p, 4);
        rewrite(&p, |l| l[1] = l[1].replace("\"kind\":\"k\"", "\"kind\":\"x\""));
        assert!(matches!(read_all(&p), Err(ReadError::Chain { line: 3 })));
    }

    #[test]
    fn removed_line_is_found() {
        let (_dir, p) = file("del");
        written(&p, 4);
        rewrite(&p, |l| drop(l.remove(1)));
        assert!(matches!(read_all(&p), Err(ReadError::Chain { line: 2 })));
    }

    #[test]
    fn inserted_line_is_found() {
        let (_dir, p) = file("ins");
        written(&p, 3);
        rewrite(&p, |l| l.insert(1, l[0].clone()));
        assert!(matches!(read_all(&p), Err(ReadError::Chain { line: 2 })));
    }

    #[test]
    fn reopened_journal_continues_the_chain() {
        let (_dir, p) = file("reopen");
        written(&p, 2);
        Journal::open(&p).unwrap().append(ev(3)).unwrap();
        assert_eq!(read_all(&p).unwrap().events.len(), 3);
    }

    #[test]
    fn missing_file_is_io_error() {
        assert!(matches!(read_all(&file("none").1), Err(ReadError::Io(_))));
    }
}
