//! Small drawing helpers shared by the screens: text fitting, clipped writes and key hints (R-121).

use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

/// Separator between the key hints of a window.
const HINT_SEP: &str = "  |  ";

/// Width in cells. Every glyph of the interface is one cell wide.
pub fn width(s: &str) -> u16 {
    u16::try_from(s.chars().count()).unwrap_or(u16::MAX)
}

/// Shortens to `w` characters, ending with an ellipsis when cut.
pub fn trunc(s: &str, w: usize) -> String {
    if s.chars().count() <= w {
        s.to_owned()
    } else if w == 0 {
        String::new()
    } else {
        let mut t: String = s.chars().take(w - 1).collect();
        t.push('…');
        t
    }
}

/// Wraps by words into lines of `w` characters, at least 8; a longer word keeps its own line.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let w = w.max(8);
    let mut out = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if cur.is_empty() {
            cur = word.to_owned();
        } else if cur.chars().count() + 1 + word.chars().count() <= w {
            cur.push(' ');
            cur.push_str(word);
        } else {
            out.push(std::mem::replace(&mut cur, word.to_owned()));
        }
    }
    if !cur.is_empty() || out.is_empty() {
        out.push(cur);
    }
    out
}

/// Writes text at a position, clipped to `max` cells and to the buffer. Returns the next x.
pub fn put(buf: &mut Buffer, x: u16, y: u16, s: &str, st: Style, max: u16) -> u16 {
    if max == 0 || !buf.area.contains(Position::new(x, y)) {
        return x;
    }
    buf.set_stringn(x, y, s, usize::from(max), st).0
}

/// Applies a style to the part of `r` inside the buffer.
pub fn fill(buf: &mut Buffer, r: Rect, st: Style) {
    buf.set_style(r.intersection(buf.area), st);
}

/// Faint horizontal rule of `w` cells.
pub fn rule(buf: &mut Buffer, x: u16, y: u16, w: u16) {
    put(buf, x, y, &"─".repeat(usize::from(w)), theme::faint(), w);
}

/// Pieces of one line, each with its style.
pub type Spans = Vec<(String, Style)>;

/// Width of all pieces in cells.
pub fn spans_width(spans: &[(String, Style)]) -> u16 {
    spans.iter().fold(0, |sum, (t, _)| sum.saturating_add(width(t)))
}

/// Writes the pieces one after another within `max` cells. Returns the next x.
pub fn put_spans(buf: &mut Buffer, x: u16, y: u16, spans: &[(String, Style)], max: u16) -> u16 {
    let end = x.saturating_add(max);
    spans
        .iter()
        .fold(x, |x, (t, st)| put(buf, x, y, t, *st, end.saturating_sub(x)))
}

/// Key hints as spans: bold key, dim word, a faint separator between the groups.
/// With `colon` it is the footer style "Key:word", otherwise the window style "Key word".
pub fn hint_spans(hints: &[(String, String)], colon: bool, separator: &str) -> Spans {
    let joint = if colon { ':' } else { ' ' };
    let mut spans = Spans::new();
    for (key, label) in hints {
        if !spans.is_empty() {
            spans.push((separator.to_owned(), theme::faint()));
        }
        spans.push((key.clone(), theme::bold()));
        spans.push((format!("{joint}{label}"), theme::dim()));
    }
    spans
}

/// Splits window hints into lines that fit `w` cells; a hint wider than `w` keeps its own line.
pub fn hint_lines(hints: &[(String, String)], w: u16) -> Vec<Spans> {
    let spans = |line: &[(String, String)]| hint_spans(line, false, HINT_SEP);
    let mut lines = Vec::new();
    let mut start = 0;
    for end in 1..=hints.len() {
        if end - start > 1 && spans_width(&spans(&hints[start..end])) > w {
            lines.push(spans(&hints[start..end - 1]));
            start = end - 1;
        }
    }
    lines.push(spans(&hints[start..]));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trunc_ends_a_cut_text_with_an_ellipsis() {
        assert_eq!(trunc("session", 7), "session");
        assert_eq!(trunc("session", 5), "sess…");
        assert_eq!(trunc("session", 1), "…");
        assert_eq!(trunc("session", 0), "");
    }

    #[test]
    fn wrap_breaks_between_words() {
        assert_eq!(wrap("one two  three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("a extraordinary b", 8), ["a", "extraordinary", "b"]);
        // The width is never less than 8.
        assert_eq!(wrap("one two", 1), ["one two"]);
        assert_eq!(wrap("", 20), [""]);
    }

    #[test]
    fn hint_lines_split_between_hints() {
        let hints = [("Enter", "open"), ("Esc", "back"), ("?", "keys")].map(|(k, l)| (k.to_owned(), l.to_owned()));
        let lines = |w| {
            let text = |line: Spans| line.into_iter().map(|(t, _)| t).collect::<String>();
            hint_lines(&hints, w).into_iter().map(text).collect::<Vec<_>>()
        };
        // The first two hints take exactly 23 cells.
        assert_eq!(lines(23), ["Enter open  |  Esc back", "? keys"]);
        assert_eq!(lines(22), ["Enter open", "Esc back  |  ? keys"]);
        assert_eq!(lines(1), ["Enter open", "Esc back", "? keys"]);
        assert_eq!(lines(80).len(), 1);
    }
}
