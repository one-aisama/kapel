//! Mutant judgments stored by fingerprint, so a mutant is not repeated on a tip (R-056).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::mutants::Candidate;

/// SHA-256 hex over path, line number, line text and change.
pub fn fingerprint(candidate: &Candidate, line_text: &str) -> String {
    let line = candidate.at.line.to_string();
    let mut hasher = Sha256::new();
    for field in [&candidate.at.path, &line, line_text, &candidate.change] {
        // The length before each field keeps the field borders unambiguous.
        hasher.update((field.len() as u64).to_le_bytes());
        hasher.update(field);
    }
    format!("{:x}", hasher.finalize())
}

/// How the run of a mutant ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Judgment {
    Killed,
    Survived,
}

/// The judgments by fingerprint and the fingerprints planned on each tip.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct JudgmentStore {
    judgments: BTreeMap<String, Judgment>,
    planned: BTreeMap<String, BTreeSet<String>>,
}

impl JudgmentStore {
    /// The mutants to create: not judged yet and not planned on this tip before.
    pub fn plan(&mut self, tip: &str, selected: &[(Candidate, String)]) -> Vec<Candidate> {
        let planned = self.planned.entry(tip.to_string()).or_default();
        let mut create = Vec::new();
        for (candidate, line_text) in selected {
            let print = fingerprint(candidate, line_text);
            if !self.judgments.contains_key(&print) && planned.insert(print) {
                create.push(candidate.clone());
            }
        }
        create
    }

    /// Keeps the first judgment of a fingerprint.
    pub fn record(&mut self, fingerprint: String, judgment: Judgment) {
        self.judgments.entry(fingerprint).or_insert(judgment);
    }

    pub fn judgment(&self, fingerprint: &str) -> Option<Judgment> {
        self.judgments.get(fingerprint).copied()
    }

    /// Clears the planned marks of a tip, after a run that ended with no result.
    pub fn abandon(&mut self, tip: &str) {
        self.planned.remove(tip);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutants::LineRef;

    fn mutant(line: u32) -> (Candidate, String) {
        let at = LineRef {
            path: "x".to_string(),
            line,
        };
        let change = "a".to_string();
        (Candidate { at, change }, "text".to_string())
    }

    #[test]
    fn second_start_on_the_same_tip_creates_nothing_even_after_a_round_trip() {
        let mut store = JudgmentStore::default();
        let selected = [mutant(1), mutant(2), mutant(1)];
        let expected = [mutant(1).0, mutant(2).0];
        assert_eq!(store.plan("t1", &selected), expected);
        assert_eq!(store.plan("t1", &selected), []);
        let json = serde_json::to_string(&store).unwrap();
        let mut restored: JudgmentStore = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.plan("t1", &selected), []);
        assert_eq!(restored.plan("t2", &selected), expected);
    }

    #[test]
    fn a_judged_mutant_is_not_recreated_and_keeps_its_first_judgment() {
        let mut store = JudgmentStore::default();
        let (candidate, text) = mutant(1);
        let print = fingerprint(&candidate, &text);
        assert_eq!(store.judgment(&print), None);
        store.record(print.clone(), Judgment::Killed);
        store.record(print.clone(), Judgment::Survived);
        let json = serde_json::to_string(&store).unwrap();
        let mut restored: JudgmentStore = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.judgment(&print), Some(Judgment::Killed));
        assert_eq!(restored.plan("t2", &[mutant(1)]), []);
    }

    #[test]
    fn every_field_and_field_border_changes_the_fingerprint() {
        let (candidate, text) = mutant(1);
        let print = fingerprint(&candidate, &text);
        assert_eq!(print.len(), 64);
        assert_ne!(fingerprint(&candidate, "changed"), print);
        assert_ne!(fingerprint(&mutant(2).0, &text), print);
        let mut other = candidate.clone();
        other.at.path = "y".to_string();
        assert_ne!(fingerprint(&other, &text), print);
        let mut other = candidate.clone();
        other.change = "b".to_string();
        assert_ne!(fingerprint(&other, &text), print);
        // The same bytes split differently between line text and change.
        other.change = "ta".to_string();
        assert_ne!(fingerprint(&other, "tex"), print);
        let mut store = JudgmentStore::default();
        store.record(print, Judgment::Survived);
        let edited = [(candidate.clone(), "changed".to_string())];
        assert_eq!(store.plan("t1", &edited), [candidate]);
    }

    #[test]
    fn abandon_returns_unjudged_mutants_of_that_tip_only() {
        let mut store = JudgmentStore::default();
        let selected = [mutant(1), mutant(2)];
        store.plan("t1", &selected);
        store.plan("t2", &selected);
        let (candidate, text) = mutant(1);
        store.record(fingerprint(&candidate, &text), Judgment::Survived);
        store.abandon("t1");
        assert_eq!(store.plan("t1", &selected), [mutant(2).0]);
        assert_eq!(store.plan("t2", &selected), []);
    }
}
