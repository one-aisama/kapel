//! Finds an earlier owner question about the same finding of a system check (P-126, R-111).

use kapel_journal::Recorded;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// An earlier question about the same finding: its inbox item and the owner's answer, None while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earlier {
    pub item_id: String,
    pub answer: Option<String>,
}

type Key = (String, String, String);

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The (check, file, rule) keys of the unit's latest findings of each system check before the seq.
fn keys_before(events: &[Recorded], project: &str, unit: &str, seq: u64) -> BTreeSet<Key> {
    let mut latest: BTreeMap<&str, BTreeSet<Key>> = BTreeMap::new();
    for e in events.iter().map(Recorded::event).filter(|e| e.seq < seq) {
        let mine = e.kind == "check_findings" && e.project == project && e.unit.as_deref() == Some(unit);
        let Some(data) = e.data.as_ref().filter(|_| mine) else {
            continue;
        };
        let check = text(data, "check");
        if matches!(check, "known red" | "quarantine") {
            continue;
        }
        let found = data.get("findings").and_then(Value::as_array).into_iter().flatten();
        let keys = found.map(|f| {
            let rule = text(f, "text").split_whitespace().next().unwrap_or_default();
            (check.to_string(), text(f, "file").to_string(), rule.to_string())
        });
        latest.insert(check, keys.collect());
    }
    latest.into_values().flatten().collect()
}

/// The latest earlier ask of the project for another unit about the same findings and files, if any.
pub fn earlier_ask(events: &[Recorded], project: &str, unit: &str, question: &str) -> Option<Earlier> {
    let mine = keys_before(events, project, unit, u64::MAX);
    let files: Vec<&str> = mine.iter().map(|k| k.1.as_str()).filter(|f| !f.is_empty()).collect();
    let all = events.iter().map(Recorded::event);
    let asks = all
        .clone()
        .filter(|e| e.kind == "center_decision" && e.project == project);
    let asks = asks.filter(|e| e.unit.as_deref().is_some_and(|u| u != unit));
    let found = asks.rev().find_map(|e| {
        let data = e.data.as_ref().filter(|d| text(d, "outcome") == "ask")?;
        let named = |q: &str| files.iter().any(|f| q.contains(f));
        let theirs = keys_before(events, project, e.unit.as_deref()?, e.seq);
        let item = text(data, "item_id").to_string();
        let open = !all
            .clone()
            .any(|w| w.kind == "inbox_item_withdrawn" && w.data.as_ref().is_some_and(|d| text(d, "item_id") == item));
        (open && !mine.is_empty() && mine.is_subset(&theirs) && named(question) && named(text(data, "question")))
            .then_some(item)
    })?;
    let answered = all
        .filter(|e| e.kind == "inbox_item_answered")
        .filter_map(|e| e.data.as_ref());
    let word = answered
        .filter(|d| text(d, "item_id") == found)
        .find_map(|d| d.get("word"));
    let answer = word.map(|w| match w.get("verdict").and_then(Value::as_str) {
        Some(verdict) => format!("{verdict}: {}", text(w, "text")),
        None => text(w, "text").to_string(),
    });
    Some(Earlier { item_id: found, answer })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::draft_in;
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use kapel_model::Role;
    use serde_json::json;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const ASK: &str = "Allow B404 in src/run.py?";

    /// U-1 and U-2 find B404 in one file; U-1 was asked `question` (item center-5); then U-2 is asked ASK.
    fn run(name: &str, texts: (&str, &str), question: &str, after: &[(&str, Value)]) -> R<Option<Earlier>> {
        let dir = TestDir::new("findingask", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let found = |text| json!({"check": "bandit", "findings": [{"file": "src/run.py", "line": 3, "text": text}]});
        core.record(draft_in(
            "p",
            "check_findings",
            Role::Program,
            Some("U-1"),
            found(texts.0),
        ))?;
        let ask = json!({"outcome": "ask", "question": question, "item_id": "center-5"});
        core.record(draft_in("p", "center_decision", Role::Center, Some("U-1"), ask))?;
        core.record(draft_in(
            "p",
            "check_findings",
            Role::Program,
            Some("U-2"),
            found(texts.1),
        ))?;
        for (kind, data) in after {
            core.record(draft_in("p", kind, Role::Owner, None, data.clone()))?;
        }
        Ok(earlier_ask(core.events_after(0), "p", "U-2", ASK))
    }

    #[test]
    fn an_open_item_about_the_same_finding_is_found() -> R {
        let got = run("open", ("B404 import subprocess", "B404 x"), ASK, &[])?;
        assert_eq!(
            got,
            Some(Earlier {
                item_id: "center-5".into(),
                answer: None
            })
        );
        Ok(())
    }

    #[test]
    fn the_owner_word_with_its_verdict_is_the_answer_and_a_withdrawn_item_is_not_found() -> R {
        let word = json!({"item_id": "center-5", "word": {"text": "allowed", "verdict": "yes"}});
        let got = run("answered", ("B404 a", "B404 b"), ASK, &[("inbox_item_answered", word)])?;
        assert_eq!(got.and_then(|e| e.answer).as_deref(), Some("yes: allowed"));
        let gone = json!({"item_id": "center-5", "reason": "stale"});
        assert_eq!(
            run("gone", ("B404 a", "B404 b"), ASK, &[("inbox_item_withdrawn", gone)])?,
            None
        );
        Ok(())
    }

    #[test]
    fn another_finding_or_a_question_about_something_else_is_not_found() -> R {
        assert_eq!(run("other", ("B404 a", "B603 b"), ASK, &[])?, None);
        assert_eq!(
            run("else", ("B404 a", "B404 b"), "Allow B404 in src/other.py?", &[])?,
            None
        );
        Ok(())
    }
}
