//! Headless rendering and input helpers for tests and shots (R-121, R-123).

use crate::app::App;
use crate::draw::hit::Hit;
use crate::sample::Sample;
use crate::screen;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

/// The app over the sample source, with the central session of shop-bot as the work area.
pub fn sample_app() -> App {
    let mut app = App::new(Box::new(Sample::default()));
    app.open_session("shop-bot");
    app
}

/// Draws one frame and gives its cell symbols, row by row.
pub fn render_grid(app: &mut App, width: u16, height: u16) -> Vec<Vec<String>> {
    // The test backend cannot fail: its error type is Infallible.
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap_or_else(|e| match e {});
    terminal.draw(|f| screen::draw(f, app)).unwrap_or_else(|e| match e {});
    let buf = terminal.backend().buffer();
    (0..buf.area.height)
        .map(|y| (0..buf.area.width).map(|x| buf[(x, y)].symbol().to_owned()).collect())
        .collect()
}

/// Draws one frame as plain text, one line per row, without trailing spaces.
pub fn render_text(app: &mut App, width: u16, height: u16) -> String {
    let mut out = String::new();
    for row in render_grid(app, width, height) {
        out.push_str(row.concat().trim_end());
        out.push('\n');
    }
    out
}

/// Presses the keys one after another, without modifiers.
pub fn press(app: &mut App, keys: &[KeyCode]) {
    for &code in keys {
        app.handle_key(KeyEvent::from(code));
    }
}

/// Presses a letter together with Ctrl.
pub fn ctrl(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}

/// Types the text, one key per character.
pub fn typed(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, &[KeyCode::Char(c)]);
    }
}

/// Clicks the topmost place of the last frame with this action; false when none was drawn.
pub fn click(app: &mut App, hit: Hit) -> bool {
    let Some(&(r, _)) = app.hits.iter().rev().find(|(_, h)| *h == hit) else {
        return false;
    };
    app.handle_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: r.x,
        row: r.y,
        modifiers: KeyModifiers::NONE,
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::Page;
    use crate::text::t;

    #[test]
    fn the_sample_top_line_shows_the_central_session_and_three_notices() {
        let text = render_text(&mut sample_app(), 160, 48);
        let counter = format!("{}3", t("shell.notices"));
        assert!(
            text.lines()
                .any(|l| l.contains("desk-linux ~/work/shop-bot") && l.contains(&counter))
        );
    }

    #[test]
    fn a_click_on_the_counter_opens_notices() {
        let mut app = sample_app();
        render_grid(&mut app, 160, 48);
        assert!(click(&mut app, Hit::Notices));
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Notices));
    }

    #[test]
    fn ctrl_s_opens_the_session_picker() {
        let mut app = sample_app();
        ctrl(&mut app, 's');
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Switch));
    }
}
