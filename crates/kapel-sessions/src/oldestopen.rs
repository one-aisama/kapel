//! The requests of one session that no answer has closed yet, read from the journal (R-006).

use kapel_journal::Recorded;

/// One permission request of a session, as the journal tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request<'a> {
    /// The tool the request is about.
    pub tool: &'a str,
    /// The index in the events of the note (`owner_request`, `executor_question`) that holds the request, if any.
    pub note: Option<usize>,
    /// Whether an answer, or the end of the turn or of the session, has closed it.
    pub closed: bool,
}

fn close_first(requests: &mut [Request<'_>]) {
    if let Some(request) = requests.iter_mut().find(|r| !r.closed) {
        request.closed = true;
    }
}

/// The requests of session `number` in the order asked. A request without a note that holds it is closed by the
/// rule's answer right after it. An owner's reply is recorded twice, by the pages right after the word and again
/// by the host: together they close one request, the first one counts and the second is absorbed.
pub fn requests<'a>(events: &'a [Recorded], number: &str) -> Vec<Request<'a>> {
    let target = format!("session/{number}");
    let mut found: Vec<Request<'a>> = Vec::new();
    let (mut noted, mut ruled, mut worded, mut owed) = (None, false, false, 0_usize);
    for (index, event) in events.iter().map(Recorded::event).enumerate() {
        let word = event.data.as_ref().filter(|_| event.kind == "owner_word");
        let after_word = std::mem::replace(&mut worded, word.is_some_and(|w| w["subject"]["target"] == *target));
        if event.who.session.as_deref() != Some(number) {
            continue;
        }
        match event.kind.as_str() {
            "owner_request" | "executor_question" => noted = Some(index),
            "permission_request" => {
                let note = noted.take();
                ruled = note.is_none();
                let tool = event.data.as_ref().and_then(|data| data.get("tool")?.as_str());
                found.push(Request {
                    tool: tool.unwrap_or_default(),
                    note,
                    closed: false,
                });
            }
            "permission_answered" if after_word => {
                close_first(&mut found);
                owed += 1;
            }
            "permission_answered" => {
                if std::mem::take(&mut ruled) {
                    if let Some(last) = found.iter_mut().rfind(|r| !r.closed) {
                        last.closed = true;
                    }
                } else if owed > 0 {
                    owed -= 1;
                } else {
                    close_first(&mut found);
                }
            }
            // The turn or the session is over: nothing of it waits any more.
            "session_result" | "owner_turn" | "session_dropped" => found.iter_mut().for_each(|r| r.closed = true),
            _ => {}
        }
    }
    found
}

/// The tool of the oldest request of session `number` that nothing has closed.
pub fn oldest_open<'a>(events: &'a [Recorded], number: &str) -> Option<&'a str> {
    requests(events, number).into_iter().find(|r| !r.closed).map(|r| r.tool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_journal::Journal;
    use serde_json::{Value, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Journal events as (session, kind, data); the session is "none" for an event of no session.
    fn journal(name: &str, events: &[(&str, &str, Value)]) -> Result<Vec<Recorded>, Box<dyn std::error::Error>> {
        let path = std::env::temp_dir().join(format!("kapel-oldestopen-{name}-{}.jsonl", std::process::id()));
        drop(std::fs::remove_file(&path));
        let mut journal = Journal::open(&path)?;
        let mut recorded = Vec::new();
        for (seq, (session, kind, data)) in events.iter().enumerate() {
            let who = json!({"role": "executor", "session": (*session != "none").then_some(*session)});
            let event = json!({"seq": seq + 1, "kind": kind, "project": "p", "who": who, "data": data});
            recorded.push(journal.append(serde_json::from_value(event)?)?);
        }
        drop(std::fs::remove_file(&path));
        Ok(recorded)
    }

    fn ask(tool: &str) -> (&'static str, &'static str, Value) {
        ("1", "permission_request", json!({"tool": tool}))
    }

    fn event(kind: &'static str) -> (&'static str, &'static str, Value) {
        ("1", kind, json!({}))
    }

    fn word() -> (&'static str, &'static str, Value) {
        ("none", "owner_word", json!({"subject": {"target": "session/1"}}))
    }

    #[test]
    fn the_oldest_request_no_answer_has_closed_is_found() -> R {
        let held = [
            ask("Read"),
            event("permission_answered"),
            event("owner_request"),
            ask("Bash"),
        ];
        let mut events = vec![event("session_created")];
        events.extend(held);
        events.extend([event("executor_question"), ask("AskUserQuestion")]);
        let all = journal("find", &events)?;
        // The rule answered Read; Bash is held by a note, the question after it.
        assert_eq!(oldest_open(&all, "1"), Some("Bash"));
        assert_eq!(oldest_open(&all, "2"), None);
        Ok(())
    }

    #[test]
    fn the_owners_reply_recorded_twice_closes_one_request() -> R {
        let mut events = vec![event("owner_request"), ask("Bash"), event("executor_question")];
        events.extend([ask("AskUserQuestion"), word(), event("permission_answered")]);
        assert_eq!(oldest_open(&journal("once", &events)?, "1"), Some("AskUserQuestion"));
        // The host's record of the same reply closes nothing more; the next one closes the question.
        events.push(event("permission_answered"));
        assert_eq!(oldest_open(&journal("twice", &events)?, "1"), Some("AskUserQuestion"));
        events.push(event("permission_answered"));
        assert_eq!(oldest_open(&journal("third", &events)?, "1"), None);
        Ok(())
    }

    #[test]
    fn a_closed_request_keeps_its_note_and_the_end_of_the_turn_closes_all() -> R {
        let mut events = vec![
            event("owner_request"),
            ask("Bash"),
            event("executor_question"),
            ask("Edit"),
        ];
        events.push(event("permission_answered"));
        let all = journal("note", &events)?;
        let found = requests(&all, "1");
        let notes: Vec<(Option<usize>, bool)> = found.iter().map(|r| (r.note, r.closed)).collect();
        assert_eq!(notes, [(Some(0), true), (Some(2), false)]);
        events.push(event("session_result"));
        assert_eq!(oldest_open(&journal("end", &events)?, "1"), None);
        Ok(())
    }
}
