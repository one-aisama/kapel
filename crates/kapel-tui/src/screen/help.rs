//! The help window: the keys of the interface, over everything until any key (R-121).

use crate::app::App;
use crate::draw::modal::{self, Extra};
use crate::draw::rows::{Table, c, cs, info};
use crate::draw::view::{View, fit};
use crate::text::t;
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// A key and what it does, as text keys; a key that reads the same in every language stands as
/// itself, which `t` returns unchanged.
const HELP: [(&str, &str); 27] = [
    ("shell.key_menu", "shell.help_menu"),
    ("shell.key_notices", "shell.help_notices"),
    ("shell.key_switch", "shell.help_switch"),
    ("/", "shell.help_commands"),
    ("Alt+←  Alt+→", "shell.help_cycle"),
    ("Enter", "shell.help_enter"),
    ("1  2  3", "shell.help_answer"),
    ("shell.key_marks", "shell.help_marks"),
    ("PgUp  PgDn", "shell.help_scroll"),
    ("↑  ↓", "shell.help_select"),
    ("←  →   Tab", "shell.help_tabs"),
    ("Esc", "shell.help_back"),
    ("shell.key_search", "shell.help_search"),
    ("shell.key_filter", "shell.help_filter"),
    ("shell.key_add_existing", "shell.help_add_existing"),
    ("shell.key_peek", "shell.help_peek"),
    ("1–9  y  n", "shell.help_reply"),
    ("shell.key_folders", "shell.help_folders"),
    ("a", "shell.help_archive"),
    ("v", "shell.help_remove"),
    ("x", "shell.help_disconnect"),
    ("shell.key_systems", "shell.help_systems"),
    ("shell.key_model", "shell.help_model"),
    ("shell.key_work", "shell.help_work"),
    ("shell.key_mouse", "shell.help_mouse"),
    ("shell.key_help", "shell.help_help"),
    ("Ctrl+C", "shell.help_quit"),
];

/// The rows of the help in two columns.
fn view() -> View {
    let table = Table::new(&[32], &[], 0);
    let row = |&(key, word): &(&str, &str)| info(vec![cs(t(key), theme::bold()), c(t(word))]).t(&table);
    let mut view = View {
        rows: HELP.iter().map(row).collect(),
        hints: vec![(t("shell.help_any"), t("shell.foot_close"))],
        ..View::default()
    };
    fit(&mut view.rows);
    view
}

/// Draws the window when help is asked for; clicks keep the places drawn under it.
pub fn draw(buf: &mut Buffer, area: Rect, app: &mut App) {
    if !app.help {
        return;
    }
    let title = t("shell.help_title");
    let extra = Extra::default();
    modal::render(buf, area, &title, &view(), &extra, &mut Vec::new(), &mut app.marks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    fn frame(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, app)).expect("frame");
        let cells = terminal.backend().buffer().content();
        cells.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn a_question_mark_on_the_home_opens_help_and_any_key_closes_it() {
        let mut app = App::new(Box::new(Offline));
        app.handle_key(KeyEvent::from(KeyCode::Char('?')));
        let shown = frame(&mut app);
        assert!(shown.contains(&t("shell.help_title")) && shown.contains(&t("shell.help_quit")));
        assert!(!shown.contains("shell."));
        app.handle_key(KeyEvent::from(KeyCode::Char('x')));
        assert!(!app.help && app.home && app.input.is_empty());
        assert!(!frame(&mut app).contains(&t("shell.help_quit")));
    }
}
