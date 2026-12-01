//! Table rows of the windows, with the state column at the right edge (R-122).

use super::rows::{Align, Kind, Row};
use super::widgets::{fill, put, trunc, width};
use super::window::{Frame, simple_row};
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// The narrowest a label may get before middle columns are dropped.
const MIN_LABEL: u16 = 14;
/// Empty columns between two table columns.
const GAP: u16 = 3;
/// The mark of the selected row.
const MARKER: &str = "›";

/// Draws one row of a window. Returns the x of the state's last character when a state was drawn.
pub fn draw_row(buf: &mut Buffer, fr: &Frame, y: u16, row: &Row, selected: bool) -> Option<u16> {
    match row.kind {
        Kind::Item | Kind::Info | Kind::Cols => table_row(buf, fr, y, row, selected),
        Kind::Blank | Kind::Head | Kind::Text | Kind::Keys => {
            simple_row(buf, fr, y, row);
            None
        }
    }
}

fn table_row(buf: &mut Buffer, fr: &Frame, y: u16, row: &Row, selected: bool) -> Option<u16> {
    let (x0, end) = (fr.x0(), fr.xr().saturating_add(1));
    let header = row.kind == Kind::Cols;
    let on = |st: Style| if selected { st.bg(theme::bar_color()) } else { st };
    // Column names are all dim; the other cells patch their own style over the base one.
    let styled = |base: Style, own: Style| on(if header { theme::dim() } else { base.patch(own) });
    if selected {
        fill(buf, Rect::new(fr.cx0, y, fr.content_w(), 1), theme::bar());
        put(buf, fr.cx0, y, MARKER, on(theme::bright()), 1);
    }
    let table = &row.table;
    let state = row.state();
    let state_w = state.map_or(0, |c| width(&c.text));
    let drawn = state.and_then(|c| {
        let x = end.saturating_sub(state_w).max(x0);
        let style = styled(theme::text(), c.style);
        let next = put(buf, x, y, &c.text, style, end.saturating_sub(x));
        (next > x).then(|| next - 1)
    });

    // Middle columns are anchored from the left edge of the reserved state width.
    let reserve = if table.state > 0 { table.state } else { state_w };
    let state_part = if reserve > 0 { reserve.saturating_add(GAP) } else { 0 };
    let span = |w: u16| w.saturating_add(GAP);
    let label_x = table.lead.iter().fold(x0, |x, &w| x.saturating_add(span(w)));
    let room = end.saturating_sub(label_x);
    let mut used = table
        .mids
        .iter()
        .fold(state_part, |sum, &(w, _)| sum.saturating_add(span(w)));
    let mut first = 0;
    for &(w, _) in &table.mids {
        if room.saturating_sub(used) >= MIN_LABEL {
            break;
        }
        used = used.saturating_sub(span(w));
        first += 1;
    }
    let label_at = table.lead.len();
    let mut right = end.saturating_sub(state_part); // exclusive end of the next column leftwards
    for (k, &(w, align)) in table.mids.iter().enumerate().skip(first).rev() {
        let left = right.saturating_sub(w);
        if let Some(c) = row.cells.get(label_at + 1 + k) {
            let text = trunc(&c.text, usize::from(w));
            let x = match align {
                Align::Left => left,
                Align::Right => left.saturating_add(w.saturating_sub(width(&text))),
            };
            put(buf, x, y, &text, styled(theme::dim(), c.style), w);
        }
        right = left.saturating_sub(GAP);
    }

    // Lead columns from the left, then the label with its tree prefix.
    let mut x = x0;
    for (k, &w) in table.lead.iter().enumerate() {
        if let Some(c) = row.cells.get(k) {
            let text = trunc(&c.text, usize::from(w));
            put(
                buf,
                x,
                y,
                &text,
                styled(theme::dim(), c.style),
                w.min(end.saturating_sub(x)),
            );
        }
        x = x.saturating_add(span(w));
    }
    let x = put(buf, x, y, &row.pre, on(theme::faint()), right.saturating_sub(x));
    if let Some(c) = row.cells.get(label_at) {
        let room = right.saturating_sub(x);
        let base = if selected {
            theme::bold()
        } else {
            theme::text().patch(c.style)
        };
        let text = trunc(&c.text, usize::from(room));
        put(buf, x, y, &text, styled(base, Style::new()), room);
    }
    drawn
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::{Table, c, item};

    /// Content columns 1 to 40: labels start at 3, states end at 38.
    const FRAME: Frame = Frame { cx0: 1, cx1: 40 };

    /// The line of a drawn row and what `draw_row` returned.
    fn drawn(fr: &Frame, row: &Row, selected: bool) -> (String, Option<u16>) {
        let mut buf = Buffer::empty(Rect::new(0, 0, 44, 1));
        let at = draw_row(&mut buf, fr, 0, row, selected);
        let line = (0..44).map(|x| buf[(x, 0)].symbol()).collect();
        (line, at)
    }

    #[test]
    fn states_of_different_length_end_at_the_same_x() {
        let table = Table::new(&[2], &[(4, Align::Right)], 7);
        let row = |state| item(["a1", "name", "12", state].map(c).to_vec()).t(&table);
        let (line, at) = drawn(&FRAME, &row("done").pre("└ "), false);
        assert_eq!(line, "   a1   └ name             12      done     ");
        assert_eq!(at, Some(38));
        let (line, at) = drawn(&FRAME, &row("waiting"), true);
        assert_eq!(line, " › a1   name               12   waiting     ");
        assert_eq!(at, Some(38));
    }

    #[test]
    fn narrow_width_drops_the_left_middle_column() {
        let table = Table::new(&[], &[(4, Align::Left), (5, Align::Left)], 4);
        let row = item(["name", "left", "right", "done"].map(c).to_vec()).t(&table);
        assert!(drawn(&FRAME, &row, false).0.contains("left   right   done"));
        let (line, at) = drawn(&Frame { cx0: 1, cx1: 34 }, &row, false);
        assert_eq!(line, "   name              right   done           ");
        assert_eq!(at, Some(32));
    }

    #[test]
    fn long_label_is_cut_with_an_ellipsis() {
        let table = Table::new(&[], &[], 4);
        let row = item(vec![c("w".repeat(60)), c("done")]).t(&table);
        let expected = format!("   {}…   done     ", "w".repeat(28));
        assert_eq!(drawn(&FRAME, &row, false).0, expected);
    }
}
