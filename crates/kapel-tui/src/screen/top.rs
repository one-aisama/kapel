//! The top line: the place of the session, notifications, context and the menu (R-123).

use super::Lay;
use crate::app::App;
use crate::draw::hit::Hit;
use crate::draw::widgets::{Spans, put, put_spans, spans_width, width};
use crate::text::t;
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

const SEPARATOR: &str = " │ ";

/// Draws the top line; the right part ends at the edge of the input box.
pub fn draw(buf: &mut Buffer, l: &Lay, app: &mut App) {
    let session = app.cur_session();
    let context = session.as_ref().map_or_else(|| "—".to_owned(), |s| s.context_label());
    let count = app.source.notices().len();
    let count_style = if count > 0 { theme::accent() } else { theme::dim() };
    let right: [(Spans, Option<Hit>); 3] = [
        (
            vec![(t("shell.notices"), theme::dim()), (count.to_string(), count_style)],
            Some(Hit::Notices),
        ),
        (vec![(context, theme::bright())], None),
        (vec![(t("shell.menu"), theme::dim())], Some(Hit::Menu)),
    ];
    let separators = width(SEPARATOR) * 2;
    let total = right.iter().map(|(s, _)| spans_width(s)).sum::<u16>() + separators;
    let start = (l.x1 + 1).saturating_sub(total);
    let place = match session {
        Some(s) => vec![(format!("{} ", s.device), theme::dim()), (s.dir, theme::bright())],
        None => vec![(t("shell.no_session"), theme::dim())],
    };
    let room = start.saturating_sub(l.x0 + 1);
    let end = put_spans(buf, l.x0, l.top, &place, room);
    app.hits.push((Rect::new(l.x0, l.top, end - l.x0, 1), Hit::Place));
    let mut x = start;
    for (i, (spans, hit)) in right.iter().enumerate() {
        if i > 0 {
            x = put(buf, x, l.top, SEPARATOR, theme::faint(), width(SEPARATOR));
        }
        let w = spans_width(spans);
        if let Some(hit) = hit {
            app.hits.push((Rect::new(x, l.top, w, 1), *hit));
        }
        x = put_spans(buf, x, l.top, spans, w);
    }
}
