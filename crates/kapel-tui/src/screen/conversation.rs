//! The work area: session line, conversation and the line of background work (R-125, R-129).

use super::Lay;
use crate::app::App;
use crate::data::work::Message;
use crate::draw::hit::Hit;
use crate::draw::widgets::{Spans, put, put_spans, trunc, width, wrap};
use crate::text::{fill, t};
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Draws the work area above the input box.
pub fn draw(buf: &mut Buffer, l: &Lay, app: &mut App) {
    session_line(buf, l, app);
    conversation(buf, l.conv, app);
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

/// The end of the conversation, moved up by the scroll, which stops at the first line.
fn conversation(buf: &mut Buffer, area: Rect, app: &mut App) {
    let messages = app.session.as_deref().map(|id| app.source.conversation(id));
    let lines = lines(&messages.unwrap_or_default(), usize::from(area.width));
    let height = usize::from(area.height);
    app.scroll = app.scroll.min(lines.len().saturating_sub(height));
    let end = lines.len() - app.scroll;
    let shown = &lines[end.saturating_sub(height)..end];
    for (y, line) in (area.y..).zip(shown) {
        put_spans(buf, area.x, y, line, area.width);
    }
    if app.scroll > 0 {
        let above = fill("work.above", &[("count", &app.scroll.to_string())]);
        let x = area.right().saturating_sub(width(&above));
        put(buf, x, area.y, &above, theme::dim(), width(&above));
    }
}

/// The lines of the messages for an area of `w` cells, an empty line after each message.
fn lines(messages: &[Message], w: usize) -> Vec<Spans> {
    let text_w = w.saturating_sub(4).max(10);
    let mut out = Vec::new();
    for message in messages {
        match message {
            Message::User(text) => prose(&mut out, "❯ ", text, text_w, theme::dim(), theme::bright()),
            Message::Agent(text) => prose(&mut out, "● ", text, text_w, theme::text(), theme::text()),
            Message::Note(text) => prose(&mut out, "· ", text, text_w, theme::dim(), theme::dim()),
            Message::Question { text, .. } => {
                prose(&mut out, "? ", text, text_w, theme::accent(), theme::bright());
            }
            Message::Tool { name, arg, result } => {
                out.push(vec![
                    ("◆ ".to_owned(), theme::faint()),
                    (name.clone(), theme::bright()),
                    (format!(" {arg}"), theme::dim()),
                ]);
                out.push(vec![(format!("  └ {result}"), theme::dim())]);
            }
            Message::Diff { file, lines } => {
                out.push(vec![(format!("  {file}"), theme::dim())]);
                out.extend(lines.iter().map(|line| {
                    let style = match line.chars().next() {
                        Some('+') => theme::bright(),
                        Some('-') => theme::dim(),
                        _ => theme::faint(),
                    };
                    vec![(format!("  {}", trunc(line, text_w - 2)), style)]
                }));
            }
        }
        out.push(Spans::new());
    }
    out
}

/// Wrapped text with a mark before its first line.
fn prose(out: &mut Vec<Spans>, mark: &str, text: &str, w: usize, mark_style: Style, style: Style) {
    for (i, part) in wrap(text, w).into_iter().enumerate() {
        let lead = if i == 0 { mark } else { "  " };
        out.push(vec![(lead.to_owned(), mark_style), (part, style)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
    use crate::source::{Offline, Source};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn frame(app: &mut App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, app)).expect("frame");
        let cells = terminal.backend().buffer().content();
        cells.iter().map(|c| c.symbol()).collect()
    }

    #[test]
    fn a_sample_message_is_shown() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        let text = frame(&mut app, 160, 48);
        assert!(text.contains("src/cart/session.rs"));
        assert!(text.contains("Allow: merge the branch fix-cart into main?"));
    }

    #[test]
    fn the_scroll_stops_at_the_first_line() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        app.scroll = 1000;
        let text = frame(&mut app, 100, 22);
        let area = crate::screen::layout(Rect::new(0, 0, 100, 22)).conv;
        let all = lines(&app.source.conversation("shop-bot"), usize::from(area.width));
        assert_eq!(app.scroll, all.len() - usize::from(area.height));
        assert!(text.contains("Continue with the plan."));
        assert!(text.contains(&fill("work.above", &[("count", &app.scroll.to_string())])));
    }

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
