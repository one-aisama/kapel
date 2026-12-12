//! Sample data of the work area.

use std::collections::BTreeMap;

use super::{Sample, processes, sessions};
use crate::data::Refusal;
use crate::data::sessions::Question;
use crate::data::work::{Background, Message, WorkSource};

/// The agent's canned reply to every message of the owner.
const REPLY: &str = "Accepted. The work is running; the result will be here when the job ends.";

/// Sample state of the work area.
pub struct State {
    /// The conversation of every session, by session id.
    conversations: BTreeMap<String, Vec<Message>>,
}

impl Default for State {
    fn default() -> Self {
        let known = sessions::State::default();
        let conversations = known.sessions.iter().map(|s| {
            let project = s.project.as_deref().unwrap_or("—");
            let messages = conversation(project, known.questions.get(&s.id));
            (s.id.clone(), messages)
        });
        Self {
            conversations: conversations.collect(),
        }
    }
}

/// The conversation of the template, ending in the open question if the session has one.
fn conversation(project: &str, question: Option<&Question>) -> Vec<Message> {
    let file = "src/cart/session.rs";
    let diff = [
        "@@ restore_cart @@",
        "-    let cart = Cart::empty();",
        "+    let cart = store.load(user_id)",
        "+        .unwrap_or_else(Cart::empty);",
        "     cart.touch();",
    ];
    let request = format!("Continue with the plan. How is the build of {project}?");
    let report = "The build is green. One item is left: the cart loses its goods after a new login. \
                  The cause is found in the session handler, the fix is ready.";
    let mut messages = vec![
        Message::User(request),
        Message::Agent(report.to_owned()),
        Message::Tool {
            name: "Edit".to_owned(),
            arg: file.to_owned(),
            result: "1 file changed, +3 −1".to_owned(),
        },
        Message::Diff {
            file: file.to_owned(),
            lines: diff.map(str::to_owned).to_vec(),
        },
        Message::Agent("The cart tests passed. Merging the branch needs a permission.".to_owned()),
    ];
    messages.extend(question.map(|q| Message::Question {
        text: q.text.clone(),
        options: q.options.clone(),
        described: false,
        marked: None,
        answered: None,
    }));
    messages
}

impl WorkSource for Sample {
    fn conversation(&self, id: &str) -> Vec<Message> {
        let found = self.work.conversations.get(id);
        found.cloned().unwrap_or_default()
    }

    fn background(&self) -> Background {
        processes::background(&self.processes.jobs)
    }

    fn send(&mut self, id: &str, text: &str) -> Result<(), Refusal> {
        let found = self.work.conversations.get_mut(id);
        let messages = found.ok_or(Refusal::NotFound)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(Refusal::Invalid);
        }
        let reply = Message::Agent(REPLY.to_owned());
        messages.extend([Message::User(text.to_owned()), reply]);
        Ok(())
    }

    fn interrupt_session(&mut self, _id: &str) -> Result<(), Refusal> {
        Ok(())
    }

    fn close_session(&mut self, _id: &str) -> Result<(), Refusal> {
        Ok(())
    }

    fn give_word(&mut self, _project: &str, kind: &str, _target: &str, _yes: bool, _text: &str) -> Result<(), Refusal> {
        let kinds = [
            "device_admission",
            "security_ban",
            "security_class_change",
            "project_weight",
        ];
        kinds.contains(&kind).then_some(()).ok_or(Refusal::Invalid)
    }

    fn answer(&mut self, id: &str, option: usize) -> Result<(), Refusal> {
        let found = self.work.conversations.get_mut(id);
        let mut newest_first = found.ok_or(Refusal::NotFound)?.iter_mut().rev();
        let last_question = newest_first.find_map(|m| match m {
            Message::Question { options, answered, .. } => Some((options.len(), answered)),
            _ => None,
        });
        let (count, answered) = last_question.ok_or(Refusal::NotFound)?;
        if answered.is_some() {
            return Err(Refusal::Already);
        }
        if option >= count {
            return Err(Refusal::Invalid);
        }
        *answered = Some(option);
        self.sessions.close_question(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::{SessionState, SessionsSource};

    #[test]
    fn the_conversation_of_shop_bot_ends_with_its_open_question() {
        let sample = Sample::default();
        let asked = sample.peek("shop-bot").question;
        let open = asked.map(|q| Message::Question {
            text: q.text,
            options: q.options,
            described: false,
            marked: None,
            answered: None,
        });
        assert!(open.is_some());
        assert_eq!(sample.conversation("shop-bot").pop(), open);
        assert!(sample.conversation("nobody").is_empty());
        assert_eq!(sample.peek("nobody").last_answer, None);
    }

    #[test]
    fn send_adds_the_message_and_the_reply() {
        let mut sample = Sample::default();
        let before = sample.conversation("cart");
        assert_eq!(sample.send("cart", "go on"), Ok(()));
        let after = sample.conversation("cart");
        assert_eq!(after.len(), before.len() + 2);
        let added = [Message::User("go on".to_owned()), Message::Agent(REPLY.to_owned())];
        assert_eq!(after[before.len()..], added);
        assert_eq!(sample.send("cart", "  "), Err(Refusal::Invalid));
        assert_eq!(sample.send("nobody", "go on"), Err(Refusal::NotFound));
    }

    #[test]
    fn an_answer_closes_the_question_once() {
        let mut sample = Sample::default();
        assert_eq!(sample.answer("shop-bot", 3), Err(Refusal::Invalid));
        assert_eq!(sample.answer("shop-bot", 2), Ok(()));
        let last = sample.conversation("shop-bot").pop();
        assert!(matches!(last, Some(Message::Question { answered: Some(2), .. })));
        assert_eq!(sample.peek("shop-bot").question, None);
        let sessions = sample.sessions();
        let asked = sessions.iter().find(|s| s.id == "shop-bot");
        assert_eq!(asked.map(|s| s.state), Some(SessionState::Active));
        assert_eq!(sample.answer("shop-bot", 0), Err(Refusal::Already));
        assert_eq!(sample.answer("cart", 0), Err(Refusal::NotFound));
    }
}
