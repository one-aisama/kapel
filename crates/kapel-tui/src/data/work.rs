//! Data and actions of the work area (R-125).

use super::Refusal;

/// One entry of the conversation with a session.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Message {
    User(String),
    Agent(String),
    Tool {
        name: String,
        arg: String,
        result: String,
    },
    Diff {
        file: String,
        lines: Vec<String>,
    },
    Question {
        text: String,
        options: Vec<String>,
        /// Whether an option carries a description.
        described: bool,
        /// The marked options of a multi-answer question; `None` for a question with one answer.
        marked: Option<Vec<usize>>,
        /// The index of the chosen option, from 0; `None` while the question is open.
        answered: Option<usize>,
    },
    Note(String),
}

/// The text of option `index` with its mark, in a multi-answer question.
pub fn with_mark(marked: Option<&[usize]>, index: usize, option: &str) -> String {
    match marked {
        Some(marked) if marked.contains(&index) => format!("[x] {option}"),
        Some(_) => format!("[ ] {option}"),
        None => option.to_owned(),
    }
}

/// How much runs in the background.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Background {
    pub jobs: usize,
    pub queued: usize,
    pub merges: usize,
}

/// What a new session starts with.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct SessionDraft {
    pub project: String,
    pub device: String,
    pub folder: String,
    pub role: String,
    pub model: String,
    pub effort: String,
    pub permissions: String,
    pub message: String,
}

/// What the work area reads and does.
pub trait WorkSource {
    /// The conversation with the session of this id, oldest first.
    fn conversation(&self, _id: &str) -> Vec<Message> {
        Vec::new()
    }

    fn background(&self) -> Background {
        Background::default()
    }

    /// Why the journal cannot be written (R-103); `None` while it is written.
    fn journal_fault(&self) -> Option<String> {
        None
    }

    /// Sends the owner's message to a session.
    fn send(&mut self, _id: &str, _text: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Continues a finished session with the owner's message; gives the id of the new session.
    fn continue_session(&mut self, _id: &str, _text: &str) -> Result<String, Refusal> {
        Err(Refusal::Unavailable)
    }

    /// What a new session of the project starts with unless changed; `None` when not known.
    fn session_defaults(&self, _project: &str) -> Option<SessionDraft> {
        None
    }

    /// Starts a session; gives the id of the new session.
    fn start_session(&mut self, _draft: &SessionDraft) -> Result<String, Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Answers the open multi-answer question of a session with its marked options.
    fn send_marked(&mut self, _id: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Answers the open question of a session; `option` counts from 0. In a multi-answer question
    /// the option is marked or unmarked and nothing is sent.
    fn answer(&mut self, _id: &str, _option: usize) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Gives the owner's yes or no of this kind about the target in the project (R-125).
    fn give_word(
        &mut self,
        _project: &str,
        _kind: &str,
        _target: &str,
        _yes: bool,
        _text: &str,
    ) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Interrupts the running turn of a session (R-125).
    fn interrupt_session(&mut self, _id: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Closes a session (R-125).
    fn close_session(&mut self, _id: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }

    /// Runs a command of the session itself.
    fn session_command(&mut self, _id: &str, _command: &str, _args: &str) -> Result<(), Refusal> {
        Err(Refusal::Unavailable)
    }
}
