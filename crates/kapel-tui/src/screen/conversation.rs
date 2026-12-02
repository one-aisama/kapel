//! The work area: the session line and the line of background work (R-125, R-129).

use super::Lay;
use crate::app::App;
use crate::draw::hit::Hit;
use crate::draw::widgets::{put, put_spans, width};
use crate::text::{fill, t};
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// Draws the work area above the input box.
pub fn draw(buf: &mut Buffer, l: &Lay, app: &mut App) {
    session_line(buf, l, app);
    let work = app.source.background();
    let counts = [work.jobs, work.queued, work.merges].map(|count| count.to_string());
    let [jobs, queued, merges] = counts.each_ref().map(String::as_str);
    let values = [("jobs", jobs), ("queued", queued), ("merges", merges)];
    let status = fill("work.background", &values);
    let room = l.x1.saturating_sub(l.x0);
    put(buf, l.x0 + 1, l.tip, &status, theme::dim(), room);
}

/// The current session and the switcher with its place among all sessions.
fn session_line(buf: &mut Buffer, l: &Lay, app: &mut App) {
    let all = app.source.sessions();
    let at = all.iter().position(|s| Some(&s.id) == app.session.as_ref());
    let line = match at.map(|i| &all[i]) {
        Some(s) => vec![
            ("◆ ".to_owned(), theme::faint()),
            (s.name.clone(), theme::text()),
            (format!("  ·  {}  ·  {}", s.state.label(), s.connection), theme::dim()),
        ],
        None => vec![(t("shell.no_session"), theme::dim())],
    };
    put_spans(buf, l.x0 + 2, l.sess, &line, l.x1.saturating_sub(l.x0 + 30));
    let label = format!("{}/{}", at.map_or(0, |i| i + 1), all.len());
    let w = width(&label) + 4;
    let x = (l.x1 + 1).saturating_sub(w);
    put(buf, x, l.sess, "‹", theme::bright(), 1);
    put(buf, x + 2, l.sess, &label, theme::dim(), width(&label));
    put(buf, x + w - 1, l.sess, "›", theme::bright(), 1);
    app.hits.push((Rect::new(x, l.sess, 2, 1), Hit::Prev));
    app.hits.push((Rect::new(x + w - 2, l.sess, 2, 1), Hit::Next));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    #[test]
    fn the_offline_source_renders_without_a_session() {
        let mut app = App::new(Box::new(Offline));
        app.home = false;
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, &mut app)).expect("frame");
        let l = crate::screen::layout(Rect::new(0, 0, 160, 48));
        let buf = terminal.backend().buffer();
        let row = |y| -> String { (0..160).map(|x| buf[(x, y)].symbol()).collect() };
        let session = row(l.sess);
        assert!(session.contains(&t("shell.no_session")) && session.contains("‹ 0/0 ›"));
        let zero = [("jobs", "0"), ("queued", "0"), ("merges", "0")];
        assert!(row(l.tip).contains(&fill("work.background", &zero)));
        assert!(app.hits.iter().any(|(_, hit)| *hit == Hit::Prev));
        assert!(app.hits.iter().any(|(_, hit)| *hit == Hit::Next));
    }
}
