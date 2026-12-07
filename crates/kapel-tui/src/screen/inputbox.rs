//! The input box: the typed text, with model, effort, connection, role and permissions on its lower border (R-125).

use super::Lay;
use crate::app::App;
use crate::data::sessions::known;
use crate::draw::widgets::{put, width};
use crate::text::t;
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::widgets::{Block, BorderType, Widget};

/// Draws the input box.
pub fn draw(buf: &mut Buffer, l: &Lay, app: &App) {
    let r = l.input;
    let block = Block::bordered().border_type(BorderType::Rounded);
    block.border_style(theme::faint()).render(r, buf);
    if let Some(s) = app.cur_session() {
        let model = s.model_label();
        let line = known(&[&model, &s.connection, &s.role, &s.permissions]);
        let label = if line.is_empty() { line } else { format!(" {line} ") };
        let x = r.right().saturating_sub(width(&label).saturating_add(2));
        if x > r.x + 2 {
            put(buf, x, r.y + 2, &label, theme::dim(), width(&label));
        }
    }
    let max = r.width.saturating_sub(4);
    let x = put(buf, r.x + 2, r.y + 1, "❯ ", theme::bright(), max);
    // The end of a long text stays in sight, with a cell left for the cursor.
    let room = max.saturating_sub(3);
    let skip = app.input.chars().count().saturating_sub(usize::from(room));
    let shown: String = app.input.chars().skip(skip).collect();
    let x = put(buf, x, r.y + 1, &shown, theme::bright(), room);
    let x = put(buf, x, r.y + 1, "▏", theme::bright(), 1);
    // The home screen without a window shows no hint.
    if app.input.is_empty() && (!app.home || app.win().is_some()) {
        let hint = t("work.input_hint");
        put(buf, x + 1, r.y + 1, &hint, theme::dim(), max.saturating_sub(4));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;

    #[test]
    fn the_typed_text_and_the_model_are_on_the_frame_of_a_sample_session() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        app.input = "run the tests".to_owned();
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, &mut app)).expect("frame");
        let l = crate::screen::layout(Rect::new(0, 0, 160, 48));
        let buf = terminal.backend().buffer();
        let row = |y| -> String { (0..160).map(|x| buf[(x, y)].symbol()).collect() };
        assert!(row(l.input.y + 1).contains("❯ run the tests▏"));
        let s = app.cur_session().expect("session");
        let model = format!("{} ({})", s.model, s.effort);
        let label = known(&[&model, &s.connection, &s.role, &s.permissions]);
        assert!(!s.role.is_empty() && !s.permissions.is_empty());
        assert!(!s.model.is_empty() && row(l.input.y + 2).contains(&label));
    }
}
