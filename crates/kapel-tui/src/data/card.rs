//! Data and actions of the project card (R-125, R-127).

use crate::data::Refusal;

/// Where a work stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkState {
    Active,
    Waiting,
    Removed,
    Postponed,
    New,
}

/// One work inside a section.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Work {
    pub id: String,
    pub title: String,
    pub state: WorkState,
    pub note: Option<String>,
}

/// The state of a section, derived from its live works.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PartState {
    Active,
    Waiting,
    Empty,
}

/// A part or sub-part; the tree of sections never changes.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Section {
    pub title: String,
    pub sections: Vec<Section>,
    pub works: Vec<Work>,
}

impl Section {
    /// Active when a live work is active, waiting when only waiting
    /// or new works are live; removed and postponed works do not count.
    pub fn state(&self) -> PartState {
        let own = self.works.iter().map(|w| w.state);
        let subs = self.sections.iter().map(|s| s.state());
        let mut state = PartState::Empty;
        for w in own {
            match w {
                WorkState::Active => return PartState::Active,
                WorkState::Waiting | WorkState::New => state = PartState::Waiting,
                WorkState::Removed | WorkState::Postponed => {}
            }
        }
        for s in subs {
            match s {
                PartState::Active => return PartState::Active,
                PartState::Waiting => state = PartState::Waiting,
                PartState::Empty => {}
            }
        }
        state
    }
}

/// The structure of a project and the journal of finished works.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Structure {
    pub parts: Vec<Section>,
    /// Date and name of each finished work.
    pub done: Vec<(String, String)>,
}

/// What the project card reads and does.
pub trait CardSource {
    /// The structure of the project with this name.
    fn structure(&self, _project: &str) -> Structure {
        Structure::default()
    }

    fn set_work_state(&mut self, _project: &str, _work: &str, _state: WorkState) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Writes the owner's word on the work.
    fn set_owner_word(&mut self, _project: &str, _work: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Adds a new work to the section that holds this work.
    fn add_remark(&mut self, _project: &str, _work: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(id: &str, state: WorkState) -> Work {
        let title = id.to_owned();
        Work {
            id: title.clone(),
            title,
            state,
            note: None,
        }
    }

    #[test]
    fn state_ignores_removed_and_postponed() {
        let works = vec![work("a", WorkState::Removed), work("b", WorkState::Postponed)];
        let mut sec = Section {
            works,
            ..Section::default()
        };
        assert_eq!(sec.state(), PartState::Empty);
        let sub = Section {
            works: vec![work("c", WorkState::New)],
            ..Section::default()
        };
        sec.sections.push(sub);
        assert_eq!(sec.state(), PartState::Waiting);
    }
}
