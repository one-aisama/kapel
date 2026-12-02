//! The footer hints: the keys that work in the current place (R-121).

use super::slash;
use crate::app::App;
use crate::text::t;

/// The keys that lead elsewhere, shown under a window and the work area.
const PLACES: [(&str, &str); 4] = [
    ("Ctrl+K", "shell.foot_menu"),
    ("Ctrl+S", "shell.foot_session"),
    ("Ctrl+W", "shell.foot_notices"),
    ("?", "shell.foot_keys"),
];

/// The keys of the open command list.
const LIST: [(&str, &str); 3] = [
    ("↑↓", "shell.foot_select"),
    ("Enter", "shell.foot_run"),
    ("Esc", "shell.foot_close"),
];

/// Pairs of a key and its word; the home screen has none.
pub fn hints(app: &App) -> Vec<(String, String)> {
    if app.win().is_some() {
        return words(&PLACES);
    }
    if slash::active(app) {
        return words(&LIST);
    }
    if app.home {
        return Vec::new();
    }
    let mut keys = vec![("Enter", "shell.foot_send"), ("/", "shell.foot_commands")];
    keys.extend(PLACES);
    // The digits answer only while the input line is empty.
    let asked = |id: &str| app.source.peek(id).question.is_some();
    if app.input.is_empty() && app.session.as_deref().is_some_and(asked) {
        keys.insert(0, ("1 2 3", "shell.foot_answer"));
    }
    words(&keys)
}

/// The keys with the texts of their words.
fn words(keys: &[(&str, &str)]) -> Vec<(String, String)> {
    keys.iter().map(|&(key, word)| (key.to_owned(), t(word))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    #[test]
    fn the_work_area_shows_the_answer_digits_only_with_an_open_question() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        let digits = ("1 2 3".to_owned(), t("shell.foot_answer"));
        let open = hints(&app);
        assert_eq!(open.first(), Some(&digits));
        app.handle_key(KeyEvent::from(KeyCode::Char('1')));
        let answered = hints(&app);
        assert_eq!(answered, open[1..]);
    }
}
