//! Keys of the screen when no window is open: the home menu and the input line (R-121, R-125).

use super::{home, slash};
use crate::app::App;
use crate::data::Refusal;
use crate::data::work::Message;
use crate::text::{fill, t};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The lines one PageUp or PageDown moves the conversation.
const PAGE: usize = 8;

/// A key with no window open; on the home screen with empty input the menu takes its keys first.
pub fn key(app: &mut App, key: KeyEvent) {
    if app.home && app.input.is_empty() && menu_key(app, key.code) {
        return;
    }
    if slash::active(app) && slash::key(app, key.code) {
        return;
    }
    match key.code {
        KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => char_key(app, c),
        KeyCode::Backspace => {
            app.input.pop();
            app.slash_sel = 0;
        }
        KeyCode::Enter => send(app),
        KeyCode::Esc => app.input.clear(),
        KeyCode::PageUp => app.scroll = app.scroll.saturating_add(PAGE),
        KeyCode::PageDown => app.scroll = app.scroll.saturating_sub(PAGE),
        _ => {}
    }
}

/// A key of the home menu; false when the menu has no use for it.
fn menu_key(app: &mut App, code: KeyCode) -> bool {
    let items = home::MENU.len();
    match code {
        KeyCode::Up => app.home_sel = (app.home_sel + items - 1) % items,
        KeyCode::Down => app.home_sel = (app.home_sel + 1) % items,
        KeyCode::Enter => home::open_item(app, app.home_sel),
        KeyCode::Esc => app.home = false,
        _ => return false,
    }
    true
}

/// A character: help, the answer to an open question, or text; a leading '/' starts the command list.
fn char_key(app: &mut App, c: char) {
    match (c, asking_session(app)) {
        ('?', _) if app.input.is_empty() => app.help = true,
        ('1'..='9', Some(id)) => {
            // The digits count the options from 1, the source from 0.
            let option = c.to_digit(10).map_or(0, |digit| digit as usize - 1);
            if let Err(refusal) = app.source.answer(&id, option) {
                refused(app, refusal);
            }
        }
        _ => {
            app.input.push(c);
            app.slash_sel = 0;
        }
    }
}

/// The current session, if a digit answers it now: empty input, its work area, an open question.
pub(super) fn asking_session(app: &App) -> Option<String> {
    if app.home || !app.input.is_empty() {
        return None;
    }
    let id = app.session.clone()?;
    let open = |message: &Message| matches!(message, Message::Question { answered: None, .. });
    app.source.conversation(&id).iter().any(open).then_some(id)
}

/// Sends the typed text to the current session; a refused text stays in the input line.
/// A finished session is continued with the text on a second Enter.
fn send(app: &mut App) {
    let text = app.input.trim().to_owned();
    if text.is_empty() {
        app.input.clear();
        send_marked(app);
        return;
    }
    let Some(id) = app.session.clone() else {
        app.say(t("shell.no_session"));
        return;
    };
    match app.source.send(&id, &text) {
        Ok(()) => sent(app),
        Err(Refusal::Finished) => {
            if app.dangerous("work.continue_confirm") {
                match app.source.continue_session(&id, &text) {
                    Ok(next) => {
                        app.session = Some(next);
                        sent(app);
                    }
                    Err(refusal) => refused(app, refusal),
                }
            }
        }
        Err(refusal) => refused(app, refusal),
    }
}

/// Enter on an empty line answers an open multi-answer question with its marked options.
fn send_marked(app: &mut App) {
    let Some(id) = asking_session(app) else {
        return;
    };
    let conversation = app.source.conversation(&id);
    let marked = conversation.iter().rev().find_map(|message| match message {
        Message::Question {
            marked, answered: None, ..
        } => marked.as_ref(),
        _ => None,
    });
    match marked.map(Vec::is_empty) {
        Some(true) => app.say(t("common.need_mark")),
        Some(false) => {
            if let Err(refusal) = app.source.send_marked(&id) {
                refused(app, refusal);
            }
        }
        None => {}
    }
}

/// The text is taken: the input line is emptied and the end of the work area is shown.
fn sent(app: &mut App) {
    app.input.clear();
    app.scroll = 0;
    app.home = false;
}

/// Shows why the source did not do the action.
pub(super) fn refused(app: &mut App, refusal: Refusal) {
    app.say(match refusal {
        Refusal::NotFound => t("work.refused_not_found"),
        Refusal::Already => t("work.refused_already"),
        Refusal::UsedBy(names) => fill("work.refused_used_by", &[("names", &names.join(", "))]),
        Refusal::Invalid => t("work.refused_invalid"),
        Refusal::Said(reason) => reason,
        Refusal::Unavailable => t("work.refused_unavailable"),
        Refusal::Finished => t("work.refused_finished"),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::work::WorkSource;
    use crate::sample::Sample;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    /// The input line and the footer line of a rendered frame.
    fn shown(app: &mut App) -> (String, String) {
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, app)).expect("frame");
        let l = crate::screen::layout(Rect::new(0, 0, 160, 48));
        let buf = terminal.backend().buffer();
        let row = |y| -> String { (0..160).map(|x| buf[(x, y)].symbol()).collect() };
        (row(l.input.y + 1), row(l.foot))
    }

    fn sample_app() -> App {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        app
    }

    fn press(app: &mut App, code: KeyCode) {
        app.handle_key(KeyEvent::from(code));
    }

    /// A source whose only session is finished and is continued as session "2".
    struct Closed;

    impl WorkSource for Closed {
        fn send(&mut self, _: &str, _: &str) -> Result<(), Refusal> {
            Err(Refusal::Finished)
        }

        fn continue_session(&mut self, id: &str, text: &str) -> Result<String, Refusal> {
            assert_eq!((id, text), ("1", "go"));
            Ok("2".to_owned())
        }
    }

    impl crate::data::sessions::SessionsSource for Closed {}
    impl crate::data::notices::NoticeSource for Closed {}
    impl crate::data::projects::ProjectsSource for Closed {}
    impl crate::data::card::CardSource for Closed {}
    impl crate::data::newproject::NewProjectSource for Closed {}
    impl crate::data::processes::ProcessSource for Closed {}
    impl crate::data::devices::DeviceSource for Closed {}
    impl crate::data::harness::HarnessSource for Closed {}
    impl crate::data::systems::SystemsSource for Closed {}
    impl crate::data::norms::NormsSource for Closed {}
    impl crate::data::settings::SettingsSource for Closed {}

    #[test]
    fn a_finished_session_is_continued_on_a_second_enter() {
        for home in [false, true] {
            let mut app = App::new(Box::new(Closed));
            app.session = Some("1".to_owned());
            app.home = home;
            app.scroll = PAGE;
            app.input = "go".to_owned();
            press(&mut app, KeyCode::Enter);
            assert_eq!(app.confirm, Some(t("work.continue_confirm")));
            assert_eq!((app.input.as_str(), app.session.as_deref()), ("go", Some("1")));
            let (input, foot) = shown(&mut app);
            assert!(input.contains("go") && foot.contains(&t("work.continue_confirm")));
            press(&mut app, KeyCode::Enter);
            assert_eq!((app.input.as_str(), app.session.as_deref()), ("", Some("2")));
            assert!(!app.home && !shown(&mut app).1.contains(&t("work.continue_confirm")));
            assert_eq!((app.scroll, app.confirm, app.toast), (0, None, None));
        }
    }

    #[test]
    fn a_refusal_is_shown_where_the_text_was_typed() {
        for home in [false, true] {
            let mut app = App::new(Box::new(crate::source::Offline));
            app.session = Some("1".to_owned());
            app.home = home;
            app.input = "go".to_owned();
            press(&mut app, KeyCode::Enter);
            let (input, foot) = shown(&mut app);
            assert!(input.contains("go") && foot.contains(&t("work.refused_unavailable")));
        }
    }

    /// A stand-in link with one open question that refuses every answer.
    struct Refusing;

    impl kapel_link::Link for Refusing {
        fn page(&mut self, _: &kapel_link::Query) -> Result<kapel_link::Page, kapel_link::LinkError> {
            let ask = kapel_link::OpenAsk {
                notification: "i".to_owned(),
                tool: "run".to_owned(),
                line: "ls".to_owned(),
                questions: vec![kapel_link::Ask {
                    question: "one?".to_owned(),
                    options: vec!["a".to_owned()],
                    multi: false,
                    descriptions: Vec::new(),
                }],
            };
            Ok(kapel_link::Page::Conversation(kapel_link::Conversation {
                session: "1".to_owned(),
                entries: Vec::new(),
                first: 0,
                total: 0,
                open: true,
                busy: false,
                ask: Some(ask),
                continued_as: None,
            }))
        }

        fn act(&mut self, _: &kapel_link::Action) -> Result<kapel_link::Done, kapel_link::LinkError> {
            Err(kapel_link::LinkError::Refused {
                reason: "no such question".to_owned(),
            })
        }
    }

    #[test]
    fn the_reason_of_a_refused_answer_is_shown() {
        let mut app = App::new(Box::new(crate::live::Live::new(Box::new(Refusing))));
        app.session = Some("1".to_owned());
        app.home = false;
        press(&mut app, KeyCode::Char('1'));
        assert_eq!(app.toast.as_deref(), Some("no such question"));
        assert!(shown(&mut app).1.contains("no such question"));
    }

    #[test]
    fn a_message_appears_with_its_reply() {
        let mut app = sample_app();
        let before = app.source.conversation("shop-bot").len();
        "go on".chars().for_each(|c| press(&mut app, KeyCode::Char(c)));
        press(&mut app, KeyCode::Enter);
        let after = app.source.conversation("shop-bot");
        assert!(app.input.is_empty() && after.len() == before + 2);
        assert_eq!(after[before], Message::User("go on".to_owned()));
        assert!(matches!(after[before + 1], Message::Agent(_)));
    }

    #[test]
    fn a_digit_answers_the_question() {
        let mut app = sample_app();
        assert_eq!(app.source.notices().len(), 3);
        press(&mut app, KeyCode::Char('9'));
        assert_eq!(app.toast, Some(t("work.refused_invalid")));
        press(&mut app, KeyCode::Char('1'));
        assert_eq!(app.source.notices().len(), 2);
        assert!(app.input.is_empty() && app.toast.is_none());
        // With no open question left a digit is text.
        press(&mut app, KeyCode::Char('1'));
        assert_eq!(app.input, "1");
    }
}
