//! Data and actions of the Sessions page (R-125).

use crate::text::t;

/// What a session is doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SessionState {
    Approval,
    Active,
    Waiting,
    Done,
}

impl SessionState {
    /// The visible name of the state.
    pub fn label(self) -> String {
        t(match self {
            Self::Approval => "common.state_approval",
            Self::Active => "common.state_active",
            Self::Waiting => "common.state_waiting",
            Self::Done => "common.state_done",
        })
    }
}

/// Place of a session in the build hierarchy. Used for structure only; never shown as a word.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Central,
    Sub,
    Line,
    Review,
    System,
    Outside,
}

/// One session as the source tells it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    pub project: Option<String>,
    pub place: Place,
    /// The id of the parent session.
    pub parent: Option<String>,
    pub device: String,
    pub dir: String,
    /// The text given by the source.
    pub age: String,
    pub state: SessionState,
    pub model: String,
    pub effort: String,
    pub role: String,
    pub permissions: String,
    pub connection: String,
    /// Context used and available, thousands of tokens.
    pub context: Option<(u32, u32)>,
    /// How a finished session ended.
    pub ended: Option<String>,
}

/// The known ones of the texts on one line; an empty text is not known.
pub fn known(parts: &[&str]) -> String {
    let known: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    known.join("  ·  ")
}

impl SessionInfo {
    /// The model with its effort, as far as they are known.
    pub fn model_label(&self) -> String {
        match (self.model.as_str(), self.effort.as_str()) {
            (model, "") => model.to_owned(),
            ("", effort) => effort.to_owned(),
            (model, effort) => format!("{model} ({effort})"),
        }
    }

    /// The context used out of the available one, or a dash when it is not known.
    pub fn context_label(&self) -> String {
        match self.context {
            Some((used, available)) => format!("{used}k / {available}k"),
            None => "—".to_owned(),
        }
    }
}

/// A question a session waits to have answered.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Question {
    pub text: String,
    pub options: Vec<String>,
    /// The marked options of a multi-answer question; `None` for a question with one answer.
    pub marked: Option<Vec<usize>>,
}

/// A short look into a session.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Peek {
    pub last_answer: Option<String>,
    pub question: Option<Question>,
}

/// What the Sessions page reads and does.
pub trait SessionsSource {
    /// All sessions the source knows.
    fn sessions(&self) -> Vec<SessionInfo> {
        Vec::new()
    }

    /// The sessions and those from outside Kapel, for the pages that show them.
    fn all_sessions(&self) -> Vec<SessionInfo> {
        self.sessions()
    }

    /// A short look into the session with this id.
    fn peek(&self, _id: &str) -> Peek {
        Peek::default()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn session(id: &str, place: Place, parent: Option<&str>) -> SessionInfo {
        SessionInfo {
            id: id.to_owned(),
            name: id.to_owned(),
            project: Some("alpha".to_owned()),
            place,
            parent: parent.map(str::to_owned),
            device: "desk-linux".to_owned(),
            dir: String::new(),
            age: String::new(),
            state: SessionState::Active,
            model: String::new(),
            effort: String::new(),
            role: String::new(),
            permissions: String::new(),
            connection: String::new(),
            context: None,
            ended: None,
        }
    }

    #[test]
    fn context_label_with_and_without_context() {
        let mut info = session("c", Place::Central, None);
        assert_eq!(info.context_label(), "—");
        info.context = Some((42, 200));
        assert_eq!(info.context_label(), "42k / 200k");
    }

    #[test]
    fn unknown_values_show_nothing() {
        let mut info = session("c", Place::Central, None);
        assert_eq!(info.model_label(), "");
        info.effort = "high".to_owned();
        assert_eq!(info.model_label(), "high");
        info.model = "opus".to_owned();
        assert_eq!(info.model_label(), "opus (high)");
        info.effort = String::new();
        assert_eq!(info.model_label(), "opus");
        assert_eq!(known(&["", "a", "", "b"]), "a  ·  b");
        assert_eq!(known(&["", ""]), "");
    }

    #[test]
    fn state_labels() {
        for (state, key) in [
            (SessionState::Approval, "common.state_approval"),
            (SessionState::Active, "common.state_active"),
            (SessionState::Waiting, "common.state_waiting"),
            (SessionState::Done, "common.state_done"),
        ] {
            assert_eq!(state.label(), t(key));
            assert_ne!(state.label(), key);
        }
    }
}
