//! Sample data of the Sessions page.

use std::collections::BTreeMap;

use super::Sample;
use crate::data::card::Link;
use crate::data::sessions::Place::{self, Central, Line, Outside, Review, Sub, System};
use crate::data::sessions::{Peek, Question, SessionInfo, SessionState, SessionsSource};
use crate::data::work::{Message, WorkSource};

/// Id, parent id (empty at the top), place, name, age, thousands of context tokens used (0: finished).
type Row = (&'static str, &'static str, Place, &'static str, &'static str, u32);

/// A parent stands above its children.
const ROWS: [Row; 15] = [
    ("shop-bot", "", Central, "shop-bot: general build", "2 min", 84),
    ("cart", "shop-bot", Sub, "Cart and payment", "14 min", 61),
    ("warehouse", "shop-bot", Sub, "Warehouse", "25 min", 47),
    ("save-cart", "cart", Line, "Line: saving the cart", "6 min", 23),
    ("restore", "cart", Line, "Line: restore after login", "9 min", 31),
    ("returns", "warehouse", Line, "Line: product return", "11 min", 18),
    ("return-review", "returns", Review, "Return review", "1 min", 9),
    ("crm-sync", "", Central, "crm-sync: general build", "40 min", 40),
    ("import", "crm-sync", Line, "Line: import from a table", "2 days", 0),
    ("quick-fixes", "", System, "\"Quick fixes\"", "1 h", 12),
    ("outside", "", Outside, "terminal on desk-linux", "3 h", 30),
    ("kapel", "", Central, "kapel: general build", "20 min", 52),
    ("shop-bot-2", "", Central, "shop-bot: general build", "3 days", 0),
    ("shop-bot-1", "", Central, "shop-bot: general build", "6 days", 0),
    ("notify", "cart", Line, "Line: chat notifications", "4 days", 0),
];

/// Sample state of the Sessions page.
pub struct State {
    pub sessions: Vec<SessionInfo>,
    /// The open question of a session, by session id.
    pub questions: BTreeMap<String, Question>,
}

impl Default for State {
    fn default() -> Self {
        let mut sessions: Vec<SessionInfo> = Vec::new();
        for row in ROWS {
            let parent = sessions.iter().find(|s| s.id == row.1);
            sessions.push(session(row, parent));
        }
        let question = Question {
            text: "Allow: merge the branch fix-cart into main?".to_owned(),
            options: ["yes", "yes, always in this project", "no"].map(str::to_owned).to_vec(),
            marked: None,
        };
        let questions = BTreeMap::from([("shop-bot".to_owned(), question)]);
        Self { sessions, questions }
    }
}

impl State {
    /// Removes the answered question of a session and makes the session active.
    pub fn close_question(&mut self, id: &str) {
        self.questions.remove(id);
        if let Some(session) = self.sessions.iter_mut().find(|s| s.id == id) {
            session.state = SessionState::Active;
        }
    }

    /// Adds a session that works on a system and returns its id.
    pub fn start_system(&mut self, name: &str) -> String {
        // Sessions are never removed, so the count gives a new id.
        let id = format!("system-session-{}", self.sessions.len());
        self.sessions.push(SessionInfo {
            id: id.clone(),
            name: name.to_owned(),
            project: None,
            place: System,
            parent: None,
            device: "desk-linux".to_owned(),
            dir: "~/.kapel/systems".to_owned(),
            age: "now".to_owned(),
            state: SessionState::Active,
            model: "opus".to_owned(),
            effort: "high".to_owned(),
            role: "executor".to_owned(),
            permissions: "default".to_owned(),
            connection: "Claude Code · account 3".to_owned(),
            context: Some((2, 200)),
            ended: None,
        });
        id
    }

    /// Adds the central session that creates a project and returns its id.
    pub fn start_creation(&mut self, project: &str, device: &str, dir: &str, link: &Link) -> String {
        // A project name may equal the id of a session, so the id is counted.
        let id = format!("creation-session-{}", self.sessions.len());
        self.sessions.push(SessionInfo {
            id: id.clone(),
            name: format!("{project}: creation"),
            project: Some(project.to_owned()),
            place: Central,
            parent: None,
            device: device.to_owned(),
            dir: dir.to_owned(),
            age: "now".to_owned(),
            state: SessionState::Active,
            model: link.model.clone(),
            effort: link.effort.clone(),
            role: "center".to_owned(),
            permissions: "default".to_owned(),
            connection: link.label.clone(),
            context: Some((2, 200)),
            ended: None,
        });
        id
    }
}

/// The session of a row; what the row does not tell follows from its parent, place and id.
fn session((id, parent_id, place, name, age, used): Row, parent: Option<&SessionInfo>) -> SessionInfo {
    let project = match (parent, id) {
        (Some(parent), _) => parent.project.clone(),
        (None, "quick-fixes") => None,
        (None, "crm-sync") => Some("crm-sync".to_owned()),
        (None, "kapel" | "outside") => Some("kapel".to_owned()),
        (None, _) => Some("shop-bot".to_owned()),
    };
    let crm = project.as_deref() == Some("crm-sync");
    let dir = match (place, &project) {
        (Line, _) => format!("~/wt/{id}"),
        (Review, _) => parent.map(|p| p.dir.clone()).unwrap_or_default(),
        (_, Some(project)) => format!("~/work/{project}"),
        (_, None) => format!("~/.kapel/{id}"),
    };
    let console = crm || matches!(id, "returns" | "return-review");
    let connection = match id {
        _ if crm => "Codex · account 1",
        "shop-bot-2" | "notify" => "Claude Code · account 2",
        "shop-bot-1" => "Claude Code · account 1",
        _ => "Claude Code · account 3",
    };
    let state = match id {
        _ if used == 0 => SessionState::Done,
        "shop-bot" => SessionState::Approval,
        "crm-sync" | "quick-fixes" | "kapel" => SessionState::Waiting,
        _ => SessionState::Active,
    };
    let ended = match place {
        Central => "connection limit reached",
        _ => "done",
    };
    let role = match place {
        Central | Sub => "center",
        Review => "reviewer",
        _ => "executor",
    };
    SessionInfo {
        id: id.to_owned(),
        name: name.to_owned(),
        project,
        place,
        parent: Some(parent_id.to_owned()).filter(|p| !p.is_empty()),
        device: if console { "console-linux" } else { "desk-linux" }.to_owned(),
        dir,
        age: age.to_owned(),
        state,
        model: if crm { "gpt-5" } else { "opus" }.to_owned(),
        effort: "high".to_owned(),
        role: role.to_owned(),
        permissions: "default".to_owned(),
        connection: connection.to_owned(),
        context: (used > 0).then_some((used, 200)),
        ended: (used == 0).then(|| ended.to_owned()),
    }
}

impl SessionsSource for Sample {
    fn sessions(&self) -> Vec<SessionInfo> {
        self.sessions.sessions.clone()
    }

    fn peek(&self, id: &str) -> Peek {
        let newest_first = self.conversation(id).into_iter().rev();
        let mut answers = newest_first.filter_map(|m| match m {
            Message::Agent(text) => Some(text),
            _ => None,
        });
        Peek {
            last_answer: answers.next(),
            question: self.sessions.questions.get(id).cloned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::tree;

    #[test]
    fn the_tree_of_shop_bot_has_the_template_shape() {
        let sessions = Sample::default().sessions();
        let rows: Vec<String> = tree(&sessions, "shop-bot")
            .into_iter()
            .map(|(index, prefix)| prefix + &sessions[index].id)
            .collect();
        let upper = ["shop-bot", "├─ cart", "│  ├─ save-cart", "│  └─ restore"];
        let lower = ["└─ warehouse", "   └─ returns", "      └─ return-review"];
        assert_eq!(rows, [&upper[..], &lower[..]].concat());
    }

    #[test]
    fn exactly_one_session_has_an_open_question() {
        let sample = Sample::default();
        let mut asking = sample.sessions();
        asking.retain(|s| sample.peek(&s.id).question.is_some());
        assert_eq!(asking.len(), 1);
        assert_eq!(asking[0].id, "shop-bot");
        assert_eq!(asking[0].state, SessionState::Approval);
        assert_eq!(sample.peek("shop-bot").question.map(|q| q.options.len()), Some(3));
    }

    #[test]
    fn finished_sessions_are_only_in_the_journal() {
        let sessions = Sample::default().sessions();
        for project in ["shop-bot", "crm-sync", "kapel"] {
            let live = tree(&sessions, project);
            assert!(!live.is_empty());
            assert!(
                live.iter()
                    .all(|&(index, _)| sessions[index].state != SessionState::Done)
            );
        }
        for s in &sessions {
            assert_eq!(s.ended.is_some(), s.state == SessionState::Done);
        }
        let journal: Vec<_> = sessions
            .iter()
            .filter_map(|s| Some((s.id.as_str(), s.ended.as_deref()?)))
            .collect();
        let limit = "connection limit reached";
        let old = [("shop-bot-2", limit), ("shop-bot-1", limit)];
        assert_eq!(journal, [("import", "done"), old[0], old[1], ("notify", "done")]);
    }
}
