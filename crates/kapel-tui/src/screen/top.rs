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
    let mut right: Vec<(Spans, Option<Hit>)> = vec![
        (
            vec![(t("shell.notices"), theme::dim()), (count.to_string(), count_style)],
            Some(Hit::Notices),
        ),
        (vec![(context, theme::bright())], None),
        (vec![(t("shell.menu"), theme::dim())], Some(Hit::Menu)),
    ];
    if app.source.journal_fault().is_some() {
        right.insert(0, (vec![(t("common.journal_fault"), theme::accent())], None));
    }
    let separators = width(SEPARATOR) * right.len().saturating_sub(1) as u16;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::Live;
    use crate::screen::layout;
    use kapel_link::{Action, Done, Health, Link, LinkError, Page, Query};

    /// A stand-in link that answers only the health query.
    struct Healthy(Option<String>);

    impl Link for Healthy {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            let journal_fault = self.0.clone();
            match query {
                Query::Health => Ok(Page::Health(Health { journal_fault })),
                _ => Err(LinkError::Unavailable { reason: String::new() }),
            }
        }

        fn act(&mut self, _action: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    #[test]
    fn the_journal_signal_shows_only_with_a_fault() {
        for fault in [Some("disk full".to_owned()), None] {
            let shown = fault.is_some();
            let mut app = App::new(Box::new(Live::new(Box::new(Healthy(fault)))));
            let area = Rect::new(0, 0, 160, 48);
            let mut buf = Buffer::empty(area);
            draw(&mut buf, &layout(area), &mut app);
            let line: String = (0..area.width).map(|x| buf[(x, 1)].symbol()).collect();
            assert_eq!(line.contains(&t("common.journal_fault")), shown, "{line}");
            assert!(line.trim_end().ends_with(&t("shell.menu")), "{line}");
        }
    }
}
