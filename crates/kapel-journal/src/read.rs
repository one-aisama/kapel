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

/// Result of reading: events in file order and whether a torn end of the file was skipped.
#[derive(Debug)]
pub struct ReadOutcome {
    pub events: Vec<Recorded>,
    /// Power loss while writing: the last line had no newline and could not be parsed, or the
    /// file ends inside a batch.
    pub torn_tail: bool,
}

/// Parses a stored line: its `prev` fingerprint, its `more` flag and the event.
pub(crate) fn parse_line(bytes: &[u8]) -> Result<(String, bool, Recorded), String> {
    let text = std::str::from_utf8(bytes).map_err(|e| e.to_string())?;
    let (prev, more, rest) = chain::detach(text)?;
    let recorded = parse_stored(&rest).map_err(|e| e.to_string())?;
    Ok((prev, more, recorded))
}

/// Reads every event. A torn last line (no newline, unparsable) is skipped and flagged;
/// any other unparsable line is an error with its 1-based number. Each line must carry the
/// fingerprint of the line before it; the first line whose fingerprint differs is `Chain`.
/// A batch whose last line (the one without `more`) is missing gives no events and is flagged.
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
    // Number of events up to the end of the last finished batch or single line.
    let mut finished = 0;
    for (i, bytes) in lines.into_iter().enumerate() {
        match parse_line(bytes) {
            Ok((prev, ..)) if prev != expected => return Err(ReadError::Chain { line: i + 1 }),
            Ok((_, more, rec)) => {
                expected = chain::fingerprint(bytes);
                out.events.push(rec);
                if !more {
                    finished = out.events.len();
                }
            }
            Err(_) if i + 1 == last && !ends_with_newline => out.torn_tail = true,
            Err(reason) => return Err(ReadError::Corrupt { line: i + 1, reason }),
        }
    }
    if finished < out.events.len() {
        out.events.truncate(finished);
        out.torn_tail = true;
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

    /// Appends hand-written lines after the file's content, one per `more` flag.
    fn batch_lines(p: &Path, first_seq: u64, flags: &[bool]) -> String {
        let mut text = std::fs::read_to_string(p).unwrap();
        for (seq, more) in (first_seq..).zip(flags) {
            let prev = text.lines().last().map(|l| chain::fingerprint(l.as_bytes()));
            let rec = Recorded::stamp(ev(seq), 5);
            let value = serde_json::to_value(rec).unwrap();
            let mut json = chain::attach(value, &prev.unwrap_or_default());
            if *more {
                json["more"] = true.into();
            }
            text.push_str(&format!("{json}\n"));
        }
        std::fs::write(p, &text).unwrap();
        text
    }

    fn seqs(out: &ReadOutcome) -> Vec<u64> {
        out.events.iter().map(|r| r.event().seq).collect()
    }

    #[test]
    fn unfinished_batch_is_dropped_and_cut_before_the_next_append() {
        for (name, cut_newline, fragment) in [
            ("plain", false, ""),
            ("nonl", true, ""),
            ("frag", false, "{\"at_ms\":5,\"se"),
        ] {
            let (_dir, p) = file(name);
            written(&p, 2);
            let mut text = batch_lines(&p, 3, &[true, true]);
            if cut_newline {
                text.pop();
            }
            std::fs::write(&p, text + fragment).unwrap();
            let out = read_all(&p).unwrap();
            assert_eq!((seqs(&out), out.torn_tail), (vec![1, 2], true), "{name}");
            Journal::open(&p).unwrap().append(ev(5)).unwrap();
            let out = read_all(&p).unwrap();
            assert_eq!((seqs(&out), out.torn_tail), (vec![1, 2, 5], false), "{name}");
        }
    }

    #[test]
    fn unfinished_batch_alone_leaves_an_empty_journal() {
        let (_dir, p) = file("alone");
        written(&p, 0);
        batch_lines(&p, 1, &[true, true]);
        Journal::open(&p).unwrap().append(ev(3)).unwrap();
        assert_eq!(seqs(&read_all(&p).unwrap()), [3]);
    }

    #[test]
    fn finished_batch_reads_whole_with_or_without_the_last_newline() {
        let (_dir, p) = file("finished");
        written(&p, 1);
        let text = batch_lines(&p, 2, &[true, true, false]);
        for content in [text.as_str(), text.trim_end()] {
            std::fs::write(&p, content).unwrap();
            let out = read_all(&p).unwrap();
            assert_eq!((seqs(&out), out.torn_tail), (vec![1, 2, 3, 4], false));
            drop(Journal::open(&p).unwrap());
            assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
        }
    }

    #[test]
    fn broken_chain_in_an_unfinished_batch_stays_after_reopen() {
        let (_dir, p) = file("batchchain");
        written(&p, 2);
        batch_lines(&p, 3, &[true, true]);
        rewrite(&p, |l| drop(l.remove(1)));
        for content_has_newline in [true, false] {
            let mut text = std::fs::read_to_string(&p).unwrap();
            if !content_has_newline {
                text.pop();
            }
            std::fs::write(&p, text).unwrap();
            drop(Journal::open(&p).unwrap());
            assert!(matches!(read_all(&p), Err(ReadError::Chain { line: 2 })));
        }
    }

    #[test]
    fn missing_file_is_io_error() {
        assert!(matches!(read_all(&file("none").1), Err(ReadError::Io(_))));
    }
}
