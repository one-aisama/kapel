//! Window rectangle and frame (R-121, R-129).
//!
//! Columns of a window between its borders L and R: the title starts at L+3, the close mark ends
//! at R-3, the content spans L+3 to R-3, labels start two columns in, states end two columns early.

use super::hit::Hit;
use super::widgets::{fill, put, trunc, width};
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
