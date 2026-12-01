//! Window rectangle and frame (R-121, R-129).
//!
//! Columns of a window between its borders L and R: the title starts at L+3, the close mark ends
//! at R-3, the content spans L+3 to R-3, labels start two columns in, states end two columns early.

use super::hit::Hit;
use super::rows::{Kind, Row};
use super::widgets::{fill, put, rule, trunc, width};
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::{Block, Clear, Widget};

/// The close mark of a window.
const CLOSE: &str = "[×]";

/// First and last content column of a window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frame {
    pub cx0: u16,
    pub cx1: u16,
}

impl Frame {
    /// Where labels start.
    pub fn x0(&self) -> u16 {
        self.cx0.saturating_add(2)
    }

    /// Last column of the state and value cells.
    pub fn xr(&self) -> u16 {
        self.cx1.saturating_sub(2)
    }

    /// Number of content columns.
    pub fn content_w(&self) -> u16 {
        self.cx1.saturating_add(1).saturating_sub(self.cx0)
    }
}

/// First row of the screen that windows may use, and the last one, between the top line and
/// the input box.
pub fn window_band(screen: Rect) -> (u16, u16) {
    let top = screen.y.saturating_add(3);
    let bottom = screen.bottom().saturating_sub(8);
    (top, bottom.max(top))
}

/// The rectangle of a window depends only on the terminal size and the window class. It is
/// centred exactly across; every window has one width, about 62% of the terminal.
pub fn window_rect(screen: Rect, small: bool) -> Rect {
    let sw = screen.width;
    let share = u16::try_from(u32::from(sw) * 5 / 8).unwrap_or(sw);
    let mut w = share.max(68).min(sw.saturating_sub(4));
    if (sw - w) % 2 == 1 {
        w = w.saturating_sub(1);
    }
    let (top, bottom) = window_band(screen);
    let avail = bottom - top + 1;
    let h = if small { avail.min(12) } else { avail };
    Rect::new(screen.x + (sw - w) / 2, top + (avail - h) / 2, w, h)
}

/// Draws a thin border with the title at the left of its top line and the close mark at the right.
pub fn frame(buf: &mut Buffer, r: Rect, title: &str, hits: &mut Vec<(Rect, Hit)>) -> Frame {
    let r = r.intersection(buf.area);
    Clear.render(r, buf);
    fill(buf, r, theme::base());
    let border = Block::bordered().border_style(theme::faint()).style(theme::base());
    border.render(r, buf);
    let right = r.right().saturating_sub(1);
    let fr = Frame {
        cx0: r.x.saturating_add(3),
        cx1: right.saturating_sub(3),
    };
    if !title.is_empty() {
        let title = trunc(title, usize::from(r.width.saturating_sub(14)));
        put(buf, r.x + 2, r.y, " ", theme::base(), 1);
        let end = put(buf, fr.cx0, r.y, &title, theme::bold(), width(&title));
        put(buf, end, r.y, " ", theme::base(), 1);
    }
    let close = right.saturating_sub(5);
    put(
        buf,
        close.saturating_sub(1),
        r.y,
        &format!(" {CLOSE} "),
        theme::dim(),
        5,
    );
    hits.push((Rect::new(close, r.y, width(CLOSE), 1), Hit::Close));
    fr
}

/// Draws a row that has no table columns: blank, section header, free text or answer keys.
/// Table rows are left untouched.
pub fn simple_row(buf: &mut Buffer, fr: &Frame, y: u16, row: &Row) {
    match row.kind {
        Kind::Head => {
            let x = fr.cx0.saturating_add(1);
            let end = fr.cx1.saturating_add(1);
            let label = row.cells.first().map_or("", |c| c.text.as_str());
            let next = put(buf, x, y, label, theme::dim(), end.saturating_sub(x));
            if next < fr.cx1 {
                rule(buf, next + 1, y, fr.cx1 - next);
            }
        }
        Kind::Text => {
            let end = fr.xr().saturating_add(1);
            row.cells.iter().fold(fr.x0(), |x, c| {
                let style = theme::text().patch(c.style);
                put(buf, x, y, &c.text, style, end.saturating_sub(x))
            });
        }
        Kind::Keys => {
            draw_keys(buf, fr, y, row);
        }
        Kind::Blank | Kind::Item | Kind::Info | Kind::Cols => {}
    }
}

/// Draws the answer keys under an item, each a bold key and a dim word. Returns the rectangle
/// and the key character of every answer that is on the screen.
pub fn draw_keys(buf: &mut Buffer, fr: &Frame, y: u16, row: &Row) -> Vec<(Rect, char)> {
    let mut answers = Vec::new();
    let mut x = fr.x0().saturating_add(2);
    let end = fr.xr().saturating_add(1);
    for pair in row.cells.chunks(2) {
        let key = pair.first().map_or("", |c| c.text.as_str());
        let word = pair.get(1).map_or("", |c| c.text.as_str());
        let start = x;
        x = put(buf, x, y, key, theme::bold(), end.saturating_sub(x));
        x = put(buf, x, y, &format!(" {word}"), theme::dim(), end.saturating_sub(x));
        if let Some(ch) = key.chars().next().filter(|_| x > start) {
            answers.push((Rect::new(start, y, x - start, 1), ch));
        }
        x = put(buf, x, y, "    ", theme::base(), end.saturating_sub(x));
    }
    answers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows;

    /// One line of the buffer between two columns, both included.
    fn line(buf: &Buffer, y: u16, from: u16, to: u16) -> String {
        (from..=to).map(|x| buf[(x, y)].symbol()).collect()
    }

    #[test]
    fn window_rect_is_centred_inside_the_screen() {
        for (w, h) in [(60, 20), (61, 21), (200, 60)] {
            let screen = Rect::new(0, 0, w, h);
            for small in [false, true] {
                let r = window_rect(screen, small);
                assert_eq!(r.intersection(screen), r);
                assert_eq!(r.x, w - r.right(), "{r:?}");
            }
        }
        let large = Rect::new(0, 0, 200, 60);
        assert_eq!(window_rect(large, false), Rect::new(38, 3, 124, 50));
        assert_eq!(window_rect(large, true), Rect::new(38, 22, 124, 12));
    }

    #[test]
    fn frame_keeps_the_rectangle_whatever_the_title() {
        let screen = Rect::new(0, 0, 60, 20);
        let r = window_rect(screen, false);
        for title in ["", "Projects", &"long ".repeat(30)] {
            let mut buf = Buffer::empty(screen);
            let mut hits = Vec::new();
            let fr = frame(&mut buf, r, title, &mut hits);
            assert_eq!((fr.cx0, fr.cx1), (r.x + 3, r.right() - 4));
            let columns = (fr.x0(), fr.xr(), fr.content_w());
            assert_eq!(columns, (r.x + 5, r.right() - 6, r.width - 6));
            assert_eq!(line(&buf, r.y, r.x, r.x), "┌");
            assert_eq!(line(&buf, r.y, r.right() - 7, r.right() - 1), " [×] ─┐");
            assert_eq!(hits, [(Rect::new(r.right() - 6, r.y, 3, 1), Hit::Close)]);
            if title == "Projects" {
                assert_eq!(line(&buf, r.y, r.x + 1, r.x + 12), "─ Projects ─");
            }
        }
    }

    const FRAME: Frame = Frame { cx0: 1, cx1: 20 };

    /// The row drawn on a line of 24 cells.
    fn drawn(row: &Row) -> Buffer {
        let mut buf = Buffer::empty(Rect::new(0, 0, 24, 1));
        simple_row(&mut buf, &FRAME, 0, row);
        buf
    }

    #[test]
    fn simple_rows_stay_in_their_columns() {
        let long = "w".repeat(30);
        let two = rows::text_cells(vec![rows::c("one "), rows::c("two")]);
        let cases = [
            (rows::blank(), " ".repeat(24)),
            (rows::item(vec![rows::c("session")]), " ".repeat(24)),
            (rows::head("Jobs"), format!("  Jobs {}   ", "─".repeat(14))),
            (rows::head(long.clone()), format!("  {}   ", "w".repeat(19))),
            (two, format!("   one two{}", " ".repeat(14))),
            (rows::text(long), format!("   {}     ", "w".repeat(16))),
        ];
        for (row, expected) in cases {
            assert_eq!(line(&drawn(&row), 0, 0, 23), expected, "{row:?}");
        }
    }

    #[test]
    fn answer_keys_return_their_rectangles() {
        let pairs = [("1", "yes"), ("2", "no"), ("3", "later")];
        let row = rows::keys(&pairs.map(|(k, w)| (k.to_owned(), w.to_owned())));
        let buf = drawn(&row);
        assert_eq!(line(&buf, 0, 0, 23), "     1 yes    2 no      ");
        assert_eq!(buf[(5, 0)].fg, theme::bold().fg.unwrap());
        assert_eq!(buf[(7, 0)].fg, theme::dim().fg.unwrap());
        let mut buf = Buffer::empty(buf.area);
        let answers = draw_keys(&mut buf, &FRAME, 0, &row);
        // The third answer has no room left, so it gets no rectangle.
        let expected = [(Rect::new(5, 0, 5, 1), '1'), (Rect::new(14, 0, 4, 1), '2')];
        assert_eq!(answers, expected);
    }
}
