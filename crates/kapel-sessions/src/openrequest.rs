//! Open requests of sessions, left unanswered by their rule, and the owner's answer to one (R-139, R-006).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use kapel_claude::Incoming;
use kapel_claude::session::{Answer, Session, SessionError};
use serde_json::{Map, Value, json};
use thiserror::Error;

/// The tool through which the model asks the user a question.
const QUESTION_TOOL: &str = "AskUserQuestion";

/// The requests a session's rule gave no answer to, kept in memory by session number.
#[derive(Debug, Default)]
pub struct OpenRequests {
    by_session: HashMap<String, Vec<Incoming>>,
}

fn id_of(request: &Incoming) -> Option<&str> {
    match request {
        Incoming::CanUseTool { request_id, .. } => Some(request_id),
        _ => None,
    }
}

impl OpenRequests {
    /// Keeps a `can_use_tool` request; false for anything else and for an id the session already holds.
    pub fn hold(&mut self, number: &str, request: &Incoming) -> bool {
        let Some(id) = id_of(request) else {
            return false;
        };
        let held = self.by_session.entry(number.to_string()).or_default();
        if held.iter().any(|r| id_of(r) == Some(id)) {
            return false;
        }
        held.push(request.clone());
        true
    }

    /// The request of the session that has waited longest.
    pub fn oldest(&self, number: &str) -> Option<&Incoming> {
        self.by_session.get(number)?.first()
    }

    /// Removes one request of the session.
    pub fn close(&mut self, number: &str, request_id: &str) {
        if let Some(held) = self.by_session.get_mut(number) {
            held.retain(|r| id_of(r) != Some(request_id));
            if held.is_empty() {
                self.by_session.remove(number);
            }
        }
    }

    /// Removes all requests of a closed session.
    pub fn forget(&mut self, number: &str) {
        self.by_session.remove(number);
    }
}

/// What the owner says to an open request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnerReply {
    Allow,
    Deny(String),
    Text(String),
    /// Question text to the chosen labels or the owner's own text.
    Answers(BTreeMap<String, Vec<String>>),
}

/// Why a reply cannot answer a request.
#[derive(Debug, Error, PartialEq)]
pub enum ReplyError {
    #[error("there is no open request")]
    NoOpenRequest,
    #[error("a text or answers fit only a question")]
    NotAQuestion,
    #[error("a question needs a text answer")]
    NeedsText,
    #[error("the text answer is blank")]
    EmptyText,
    #[error("one text cannot answer several questions")]
    SeveralQuestions,
    #[error("the question request has no readable question")]
    BadQuestion,
    #[error("the answers do not fit the questions of the request")]
    AnswersDoNotFit,
}

/// The answer to send to the session for the owner's reply to this request.
///
/// A text answers a question natively: an allow whose updated input holds the same questions and
/// the text as the answer to the only one (`docs/claude-code-stream.md`, "Answering a question").
/// `Answers` does the same for every question of the request.
/// A plain allow would run the question with no answer, so a question refuses it.
pub fn answer_for(request: &Incoming, reply: &OwnerReply) -> Result<Answer, ReplyError> {
    let Incoming::CanUseTool { tool_name, input, .. } = request else {
        return Err(ReplyError::NoOpenRequest);
    };
    match (tool_name == QUESTION_TOOL, reply) {
        (_, OwnerReply::Deny(why)) => Ok(Answer::Deny(why.clone())),
        (false, OwnerReply::Allow) => Ok(Answer::Allow),
        (false, OwnerReply::Text(_) | OwnerReply::Answers(_)) => Err(ReplyError::NotAQuestion),
        (true, OwnerReply::Allow) => Err(ReplyError::NeedsText),
        (true, OwnerReply::Text(text)) if text.trim().is_empty() => Err(ReplyError::EmptyText),
        (true, OwnerReply::Text(text)) => answered(&input["questions"], text),
        (true, OwnerReply::Answers(answers)) => answered_each(&input["questions"], answers),
    }
}

/// Whether some item comes twice.
fn repeats<'a>(items: impl IntoIterator<Item = &'a str>) -> bool {
    let mut seen = BTreeSet::new();
    !items.into_iter().all(|item| seen.insert(item))
}

/// The native answer of one text to the only question of the array `questions`.
fn answered(questions: &Value, text: &str) -> Result<Answer, ReplyError> {
    let texts: Option<Vec<&str>> = questions
        .as_array()
        .and_then(|all| all.iter().map(|q| q["question"].as_str()).collect());
    match texts.as_deref() {
        None | Some([]) => Err(ReplyError::BadQuestion),
        Some(all) if repeats(all.iter().copied()) => Err(ReplyError::BadQuestion),
        Some([question]) => Ok(Answer::AllowWith(
            json!({"questions": questions, "answers": {*question: text}}),
        )),
        Some(_) => Err(ReplyError::SeveralQuestions),
    }
}

/// The native answer to every question of the array `questions`: an array of labels for a
/// `multiSelect` question, one string for any other.
fn answered_each(questions: &Value, answers: &BTreeMap<String, Vec<String>>) -> Result<Answer, ReplyError> {
    let all = questions
        .as_array()
        .filter(|all| !all.is_empty())
        .ok_or(ReplyError::BadQuestion)?;
    if repeats(all.iter().filter_map(|q| q["question"].as_str())) {
        return Err(ReplyError::BadQuestion);
    }
    if answers.values().flatten().any(|value| value.trim().is_empty()) {
        return Err(ReplyError::EmptyText);
    }
    let mut given = Map::new();
    for question in all {
        let text = question["question"].as_str().ok_or(ReplyError::BadQuestion)?;
        let values = answers.get(text).ok_or(ReplyError::AnswersDoNotFit)?;
        if repeats(values.iter().map(String::as_str)) {
            return Err(ReplyError::AnswersDoNotFit);
        }
        let value = match (question["multiSelect"] == true, values.as_slice()) {
            (true, [_, ..]) => json!(values),
            (false, [one]) => json!(one),
            _ => return Err(ReplyError::AnswersDoNotFit),
        };
        given.insert(text.to_string(), value);
    }
    if answers.keys().any(|key| !given.contains_key(key)) {
        return Err(ReplyError::AnswersDoNotFit);
    }
    Ok(Answer::AllowWith(json!({"questions": questions, "answers": given})))
}

/// Why the owner's reply did not reach the session.
#[derive(Debug, Error)]
pub enum OpenAnswerError {
    #[error(transparent)]
    Reply(#[from] ReplyError),
    #[error(transparent)]
    Session(#[from] SessionError),
}

/// Sends the owner's reply as the answer to the oldest open request of the session (R-139).
///
/// The request is closed only after a successful send: a refused reply or a failed send leaves it
/// open. The caller passes the live session of this number and records `permission_answered` itself.
pub async fn answer_open(
    open: &mut OpenRequests,
    number: &str,
    reply: &OwnerReply,
    session: &mut Session,
) -> Result<(), OpenAnswerError> {
    let request = open.oldest(number).ok_or(ReplyError::NoOpenRequest)?.clone();
    let answer = answer_for(&request, reply)?;
    session.answer(&request, answer).await?;
    if let Some(id) = id_of(&request) {
        open.close(number, id);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use kapel_claude::parse_line;

    use super::*;

    fn ask(id: &str, tool: &str) -> Incoming {
        Incoming::CanUseTool {
            request_id: id.into(),
            tool_name: tool.into(),
            input: Value::Null,
        }
    }

    #[test]
    fn every_pair_of_the_table() {
        let text = |t: &str| OwnerReply::Text(t.into());
        let deny = OwnerReply::Deny("no".into());
        let denied = |m: &str| Ok(Answer::Deny(m.into()));
        let cases = [
            ("Bash", OwnerReply::Allow, Ok(Answer::Allow)),
            ("Bash", deny.clone(), denied("no")),
            ("Bash", text("yes"), Err(ReplyError::NotAQuestion)),
            (QUESTION_TOOL, text("blue"), Err(ReplyError::BadQuestion)),
            (QUESTION_TOOL, text(" \n"), Err(ReplyError::EmptyText)),
            (QUESTION_TOOL, deny.clone(), denied("no")),
            (QUESTION_TOOL, OwnerReply::Allow, Err(ReplyError::NeedsText)),
        ];
        for (tool, reply, expected) in cases {
            assert_eq!(answer_for(&ask("q", tool), &reply), expected, "{tool} {reply:?}");
        }
        for reply in [OwnerReply::Allow, deny, text("yes"), answers(&[("a?", &["x"])])] {
            let got = answer_for(&Incoming::Other(Value::Null), &reply);
            assert_eq!(got, Err(ReplyError::NoOpenRequest), "{reply:?}");
        }
    }

    #[test]
    fn a_text_allows_the_recorded_question_with_its_answer() -> Result<(), Box<dyn std::error::Error>> {
        let line = r#"{"type":"control_request","request_id":"0793c0f1-5235-48c4-ae6f-d783a8f56674","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","display_name":"AskUserQuestion","input":{"questions":[{"question":"Which colour do you prefer?","header":"Colour","options":[{"label":"Red","description":"Choose red"},{"label":"Blue","description":"Choose blue"},{"label":"Green","description":"Choose green"}],"multiSelect":false}]},"tool_use_id":"toolu_012YnX3jt9wFS6hUJx8CNget","requires_user_interaction":true}}"#;
        let asked = parse_line(line)?;
        let recorded: Value = serde_json::from_str(line)?;
        let questions = &recorded["request"]["input"]["questions"];
        let want = json!({"questions": questions, "answers": {"Which colour do you prefer?": "Blue"}});
        let got = answer_for(&asked, &OwnerReply::Text("Blue".into()));
        assert_eq!(got, Ok(Answer::AllowWith(want)));
        Ok(())
    }

    #[test]
    fn a_text_refuses_several_questions_and_unreadable_ones() {
        let one = json!({"question":"a?"});
        let bad = || Err(ReplyError::BadQuestion);
        let cases = [
            (json!([one, {"question":"b?"}]), Err(ReplyError::SeveralQuestions)),
            (json!([one, one]), bad()),
            (json!([]), bad()),
            (json!("a?"), bad()),
            (json!([{"header":"h"}]), bad()),
            (json!([one, {"question":1}]), bad()),
        ];
        for (questions, expected) in cases {
            let asked = Incoming::CanUseTool {
                request_id: "q".into(),
                tool_name: QUESTION_TOOL.into(),
                input: json!({"questions": questions}),
            };
            let got = answer_for(&asked, &OwnerReply::Text("blue".into()));
            assert_eq!(got, expected, "{questions}");
        }
    }

    fn asking(questions: &Value) -> Incoming {
        Incoming::CanUseTool {
            request_id: "q".into(),
            tool_name: QUESTION_TOOL.into(),
            input: json!({"questions": questions}),
        }
    }

    fn answers(pairs: &[(&str, &[&str])]) -> OwnerReply {
        let owned = |values: &[&str]| values.iter().map(ToString::to_string).collect();
        OwnerReply::Answers(pairs.iter().map(|(q, v)| ((*q).to_string(), owned(v))).collect())
    }

    #[test]
    fn answers_cover_two_questions_one_of_them_multi_select() {
        let questions = json!([
            {"question": "a?", "header": "A", "multiSelect": false},
            {"question": "b?", "header": "B", "multiSelect": true},
        ]);
        for chosen in [&["x", "y"][..], &["x"]] {
            let got = answer_for(&asking(&questions), &answers(&[("a?", &["Red"]), ("b?", chosen)]));
            let want = json!({"questions": questions, "answers": {"a?": "Red", "b?": chosen}});
            assert_eq!(got, Ok(Answer::AllowWith(want)));
        }
    }

    #[test]
    fn answers_work_on_one_single_select_question() {
        let questions = json!([{"question": "a?"}]);
        let got = answer_for(&asking(&questions), &answers(&[("a?", &["my own text"])]));
        let want = json!({"questions": questions, "answers": {"a?": "my own text"}});
        assert_eq!(got, Ok(Answer::AllowWith(want)));
    }

    #[test]
    fn answers_that_cannot_answer_are_refused() {
        let asked = asking(&json!([{"question": "a?"}, {"question": "b?", "multiSelect": true}]));
        let one: &[&str] = &["x"];
        let unfit = ReplyError::AnswersDoNotFit;
        let cases = [
            (answers(&[("a?", one)]), &unfit),
            (answers(&[("a?", one), ("b?", one), ("c?", one)]), &unfit),
            (answers(&[("a?", &[]), ("b?", one)]), &unfit),
            (answers(&[("a?", &["x", "y"]), ("b?", one)]), &unfit),
            (answers(&[("a?", one), ("b?", &[])]), &unfit),
            (answers(&[("a?", one), ("b?", &["x", "x"])]), &unfit),
            (answers(&[("a?", &[" "]), ("b?", one)]), &ReplyError::EmptyText),
            (answers(&[("a?", one), ("b?", &["x", "\n"])]), &ReplyError::EmptyText),
        ];
        for (reply, expected) in cases {
            assert_eq!(answer_for(&asked, &reply).as_ref(), Err(expected), "{reply:?}");
        }
        let twice = json!([{"question": "a?"}, {"question": "a?"}]);
        for questions in [json!([]), json!([{"header": "h"}]), twice] {
            let got = answer_for(&asking(&questions), &answers(&[("a?", one)]));
            assert_eq!(got, Err(ReplyError::BadQuestion), "{questions}");
        }
        let got = answer_for(&ask("p", "Bash"), &answers(&[("a?", one)]));
        assert_eq!(got, Err(ReplyError::NotAQuestion));
    }

    #[test]
    fn hold_refuses_a_non_request_and_a_repeated_id() {
        let mut open = OpenRequests::default();
        assert!(!open.hold("S-1", &Incoming::Other(Value::Null)));
        assert_eq!(open.oldest("S-1"), None);
        assert!(open.hold("S-1", &ask("a", "Bash")));
        assert!(!open.hold("S-1", &ask("a", "Write")));
        assert!(open.hold("S-2", &ask("a", "Bash")));
    }

    #[test]
    fn oldest_first_close_one_and_forget_one_session() {
        let mut open = OpenRequests::default();
        for id in ["a", "b", "c"] {
            assert!(open.hold("S-1", &ask(id, "Bash")));
        }
        assert!(open.hold("S-2", &ask("z", "Bash")));
        assert_eq!(open.oldest("S-1"), Some(&ask("a", "Bash")));
        open.close("S-1", "b");
        assert_eq!(open.oldest("S-1"), Some(&ask("a", "Bash")));
        open.close("S-1", "a");
        assert_eq!(open.oldest("S-1"), Some(&ask("c", "Bash")));
        open.forget("S-1");
        assert_eq!(open.oldest("S-1"), None);
        assert_eq!(open.oldest("S-2"), Some(&ask("z", "Bash")));
    }

    #[test]
    fn closing_the_last_request_leaves_nothing_behind() {
        let mut open = OpenRequests::default();
        assert!(open.hold("S-1", &ask("a", "Bash")));
        open.close("S-1", "a");
        assert_eq!(open.oldest("S-1"), None);
        assert!(!open.by_session.contains_key("S-1"));
        assert!(open.hold("S-1", &ask("a", "Bash")));
    }
}
