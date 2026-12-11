//! Body of a window: the rows of its page (R-121).

use super::hit::Hit;
use super::modal::Marks;
use super::rows::{Kind, Row};
use super::table::draw_row;
use super::view::View;
use super::widgets::{put, rule};
use super::window::{Frame, draw_keys};
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// Draws the rows of the view into `area`: the rows between the borders that are left under
/// the tab and search rows. The lower panel stands under a rule when there is room for it;
/// the list above it scrolls so that the selected item and its answer keys stay visible.
/// `at` is the selected item and the line offset inside it, used when it is taller than the list.
pub fn body(
    buf: &mut Buffer,
    fr: &Frame,
    area: Rect,
    view: &View,
    at: (usize, usize),
    hits: &mut Vec<(Rect, Hit)>,
    marks: &mut Marks,
) {
    let mut list_h = usize::from(area.height);
    let panel_h = if view.panel.is_empty() { 0 } else { view.panel.len() + 1 };
    if panel_h > 0 && list_h > panel_h + 2 {
        list_h -= panel_h;
        let py = area.y + u16::try_from(list_h).unwrap_or(0);
        rule(buf, area.x, py, area.width);
        for (i, row) in view.panel.iter().enumerate() {
            let y = py + 1 + u16::try_from(i).unwrap_or(0);
            body_row(buf, fr, y, row, false, None, hits, marks);
        }
    }
    list(buf, fr, (area.y, list_h), view, at, hits, marks);
}

/// The scrolling list of rows, starting at the row `y` and `list_h` rows high.
fn list(
    buf: &mut Buffer,
    fr: &Frame,
    (y, list_h): (u16, usize),
    view: &View,
    (sel, line): (usize, usize),
    hits: &mut Vec<(Rect, Hit)>,
    marks: &mut Marks,
) {
    let selectable = view.selectable();
    // Without selectable rows the position is a line to scroll to.
    let sel = match selectable {
        0 => sel,
        n => sel.min(n - 1),
    };
    let items = view.rows.iter().enumerate().filter(|(_, r)| r.kind == Kind::Item);
    let sel_row = items.map(|(i, _)| i).nth(sel).unwrap_or(0);
    // The item reaches down to its answer keys, over the lines of text between them.
    let below = view.rows.iter().enumerate().skip(sel_row + 1);
    let own = below.take_while(|(_, r)| r.kind != Kind::Item);
    let last = own
        .filter(|(_, r)| r.kind == Kind::Keys)
        .map(|(i, _)| i)
        .last()
        .unwrap_or(sel_row);
    let below = view.rows.iter().skip(sel_row + 1);
    let height = 1 + below.take_while(|r| matches!(r.kind, Kind::Text | Kind::Keys)).count();
    marks.page = list_h;
    marks.over = match selectable {
        0 => 0,
        _ => height.saturating_sub(list_h),
    };
    let off = if selectable == 0 {
        sel.min(view.rows.len().saturating_sub(list_h))
    } else if marks.over > 0 {
        sel_row + line.min(marks.over)
    } else {
        (last + 1).saturating_sub(list_h).min(sel_row)
    };
    let before = view.rows.iter().take(off).filter(|r| r.kind == Kind::Item).count();
    let (mut next, mut owner) = (before, before.checked_sub(1));
    for (i, row) in view.rows.iter().skip(off).take(list_h).enumerate() {
        let ry = y + u16::try_from(i).unwrap_or(0);
        let selected = row.kind == Kind::Item && selectable > 0 && next == sel;
        body_row(buf, fr, ry, row, selected, owner, hits, marks);
        if row.kind == Kind::Item {
            hits.push((Rect::new(fr.cx0, ry, fr.content_w(), 1), Hit::Row(next)));
            owner = Some(next);
            next += 1;
        }
    }
    if view.rows.len() > list_h && list_h > 0 {
        let thumb = (list_h * list_h / view.rows.len()).max(1);
        let max_off = view.rows.len() - list_h;
        let pos = (off * (list_h - thumb)).checked_div(max_off).unwrap_or(0);
        for k in 0..thumb {
            put(
                buf,
                fr.cx1,
                y + u16::try_from(pos + k).unwrap_or(0),
                "┃",
                theme::dim(),
                1,
            );
        }
    }
}

/// Draws one row; answer keys belong to the item `owner` above them.
#[allow(
    clippy::too_many_arguments,
    reason = "one row needs the buffer, frame, place, hits and marks"
)]
fn body_row(
    buf: &mut Buffer,
    fr: &Frame,
    y: u16,
    row: &Row,
    selected: bool,
    owner: Option<usize>,
    hits: &mut Vec<(Rect, Hit)>,
    marks: &mut Marks,
) {
    if row.kind == Kind::Keys {
        for (rect, ch) in draw_keys(buf, fr, y, row) {
            hits.extend(owner.map(|i| (rect, Hit::Answer(i, ch))));
        }
    } else if let Some(x) = draw_row(buf, fr, y, row, selected) {
        marks.state.push((y, x));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::{c, item, keys, text};

    const FR: Frame = Frame { cx0: 3, cx1: 40 };

    fn numbered(n: usize) -> View {
        let rows = (0..n).map(|k| item(vec![c(format!("desk-linux-{k}")), c("up")]));
        View {
            rows: rows.collect(),
            ..View::default()
        }
    }

    fn drawn(view: &View, at: (usize, usize), h: u16) -> (Buffer, Vec<(Rect, Hit)>, Marks) {
        let mut buf = Buffer::empty(Rect::new(0, 0, 44, h));
        let (mut hits, mut marks) = (Vec::new(), Marks::default());
        let area = Rect::new(1, 0, 42, h);
        body(&mut buf, &FR, area, view, at, &mut hits, &mut marks);
        (buf, hits, marks)
    }

    #[test]
    fn the_selected_item_scrolls_to_its_last_answer_row() {
        let two = |n: &str| item(vec![c(n.to_owned())]);
        let answer = |k: &str| keys(&[(k.to_owned(), "word".to_owned())]);
        let view = View {
            rows: vec![two("x"), two("a"), answer("1"), text("more"), answer("2"), two("b")],
            ..View::default()
        };
        let (_, hits, _) = drawn(&view, (1, 0), 4);
        let shown: Vec<_> = hits.iter().map(|(_, h)| *h).collect();
        assert!(shown.contains(&Hit::Answer(1, '1')), "{hits:?}");
        assert!(shown.contains(&Hit::Answer(1, '2')), "{hits:?}");
    }

    #[test]
    fn a_long_list_scrolls_to_the_selection() {
        let (buf, hits, _) = drawn(&numbered(30), (20, 0), 6);
        let shown: Vec<_> = hits.iter().map(|(_, h)| *h).collect();
        assert_eq!(shown, (15..21).map(Hit::Row).collect::<Vec<_>>());
        assert_eq!(buf[(FR.cx0, 5)].symbol(), "›");
        assert_eq!(buf[(FR.cx1, 3)].symbol(), "┃");
    }

    #[test]
    fn state_cells_end_at_one_x_and_the_border_stays_clear() {
        let mut view = numbered(4);
        view.panel = vec![text("note")];
        let (buf, _, marks) = drawn(&view, (1, 0), 12);
        assert_eq!(marks.state.len(), 4);
        assert!(marks.state.iter().all(|&(_, x)| x == FR.xr()));
        for y in 0..12 {
            assert_eq!(buf[(0, y)].symbol(), " ");
            assert_eq!(buf[(43, y)].symbol(), " ");
            assert_eq!(buf[(FR.cx1, y)].symbol(), if y == 10 { "─" } else { " " });
        }
        assert_eq!(buf[(1, 10)].symbol(), "─");
    }

    #[test]
    fn answer_hits_point_to_the_item_above_the_keys() {
        let mut view = numbered(3);
        let pair = [("1".to_owned(), "yes".to_owned())];
        view.rows.insert(2, keys(&pair));
        let (_, hits, _) = drawn(&view, (1, 0), 4);
        let answers: Vec<_> = hits.iter().filter(|(_, h)| matches!(h, Hit::Answer(..))).collect();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].1, Hit::Answer(1, '1'));
        assert_eq!(answers[0].0.y, 2);
    }

    #[test]
    fn a_tall_item_is_drawn_from_its_line_offset_within_its_height() {
        let mut view = numbered(3);
        let mut own: Vec<_> = (0..6).map(|k| text(format!("line-{k}"))).collect();
        own.push(keys(&[("1".to_owned(), "yes".to_owned())]));
        view.rows.splice(2..2, own);
        let seen = |line| {
            let (buf, hits, marks) = drawn(&view, (1, line), 4);
            let cells: String = buf.content.iter().map(|c| c.symbol()).collect();
            let answers: Vec<_> = hits.into_iter().filter(|(_, h)| matches!(h, Hit::Answer(..))).collect();
            (cells, answers, marks.over)
        };
        let (cells, answers, over) = seen(0);
        assert!(cells.contains("desk-linux-1") && cells.contains("line-2"), "{cells}");
        assert!(!cells.contains("line-3") && answers.is_empty(), "{cells}");
        assert_eq!(over, 4);
        for line in [4, 99] {
            let (cells, answers, over) = seen(line);
            assert!(!cells.contains("desk-linux-1") && !cells.contains("line-2"), "{cells}");
            assert!(cells.contains("line-3") && !cells.contains("desk-linux-2"), "{cells}");
            assert_eq!(answers.len(), 1);
            assert_eq!((answers[0].0.y, answers[0].1), (3, Hit::Answer(1, '1')));
            assert_eq!(over, 4);
        }
        assert_eq!(drawn(&view, (0, 3), 4).2.over, 0);
    }
}
