//! Session notes: how a session rule tells the program what to journal (R-006, R-015).

use std::sync::{Arc, Mutex, PoisonError};

use serde_json::Value;

/// One thing a session rule wants journalled.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub kind: String,
    pub data: Value,
}

/// Notes shared between the rules of a session and the program; clones see the same list.
#[derive(Debug, Clone, Default)]
pub struct Notes(Arc<Mutex<Vec<Note>>>);

impl Notes {
    /// Appends one note.
    pub fn add(&self, kind: impl Into<String>, data: Value) {
        let note = Note {
            kind: kind.into(),
            data,
        };
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(note);
    }

    /// Returns the notes in the order they were added and empties the list.
    pub fn take(&self) -> Vec<Note> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn take_returns_notes_of_all_clones_once() {
        let notes = Notes::default();
        notes.add("first", json!(1));
        notes.clone().add("second", json!(2));
        let kinds: Vec<_> = notes.take().into_iter().map(|n| (n.kind, n.data)).collect();
        assert_eq!(kinds, [("first".into(), json!(1)), ("second".into(), json!(2))]);
        assert_eq!(notes.take(), []);
    }
}
