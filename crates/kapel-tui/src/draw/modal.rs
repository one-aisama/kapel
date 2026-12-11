//! A window: frame and tab row around its body (R-121, R-129).

use super::body::body;
use super::hit::Hit;
use super::view::View;
use super::widgets::{hint_lines, put, put_spans, rule, spans_width, trunc, width};
use super::window::{frame, window_rect};
use crate::text::t;
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// What the window shows besides its view.
#[derive(Clone, Debug, Default)]
pub struct Extra {
    pub sel: usize,
    /// The query and whether it is being typed now.
    pub search: (String, bool),
    /// Line offset inside a selected item that is taller than the list.
    pub line: usize,
    /// Message line: text and style.
    pub msg: Option<(String, Style)>,
    /// Text entry: label and text.
    pub edit: Option<(String, String)>,
}

/// Where the parts of the last frame are.
#[derive(Clone, Debug, Default)]
pub struct Marks {
    pub win: Option<Rect>,
    /// Row and x of the last character of every state cell drawn in the window.
    pub state: Vec<(u16, u16)>,
    /// First and last content column of the window.
    pub content: Option<(u16, u16)>,
    /// Lines of the selected item that do not fit in the list; 0 when it fits.
    pub over: usize,
    /// Rows of the list in the last draw.
    pub page: usize,
    /// Row of the window hints.
    pub hints_y: Option<u16>,
    pub home_box: Option<Rect>,
    /// Row, first x and last x of every command in the home menu.
    pub home_keys: Vec<(u16, u16, u16)>,
}

/// Draws the window of a view over the screen.
pub fn render(
    buf: &mut Buffer,
    screen: Rect,
    title: &str,
    view: &View,
    extra: &Extra,
    hits: &mut Vec<(Rect, Hit)>,
    marks: &mut Marks,
) {
    let r = window_rect(screen, view.small);
    let fr = frame(buf, r, title, hits);
    marks.win = Some(r);
    marks.content = Some((fr.cx0, fr.cx1));
    marks.state.clear();
    marks.hints_y = None;
    let (inner_x, inner_w) = (r.x + 1, r.width.saturating_sub(2));
    let bottom = r.bottom().saturating_sub(1);
    let mut y = r.y + 1;
    if view.tabs.is_empty() {
        y += 1;
    } else {
        // When the tabs do not fit, start from a later one so the active tab stays visible.
        let active = view.tab.min(view.tabs.len() - 1);
        let mut start = 0;
        let used = |from: usize| view.tabs[from..=active].iter().map(|t| width(t) + 2).sum::<u16>();
        while start < active && used(start) > fr.content_w() + 2 {
            start += 1;
        }
        let mut x = fr.cx0;
        let end = fr.cx1.saturating_add(1);
        for (i, tab) in view.tabs.iter().enumerate().skip(start) {
            let style = if i == active { theme::bold() } else { theme::dim() };
            let next = put(buf, x, y, tab, style, end.saturating_sub(x));
            if next > x {
                hits.push((Rect::new(x, y, next - x, 1), Hit::Tab(i)));
            }
            x = next + 2;
        }
        rule(buf, inner_x, y + 1, inner_w);
        y += 2;
    }
    if view.search {
        let (query, typing) = &extra.search;
        let room = fr.content_w().saturating_sub(2);
        if *typing || !query.is_empty() {
            let next = put(buf, fr.cx0 + 1, y, &format!("/ {query}"), theme::bright(), room);
            if *typing {
                put(buf, next, y, "▏", theme::bright(), 1);
            }
        } else {
            put(buf, fr.cx0 + 1, y, &t("common.search_hint"), theme::dim(), room);
        }
        if let Some((key, label)) = &view.filter {
            let spans = vec![(key.clone(), theme::dim_bold()), (format!(" {label}"), theme::dim())];
            let w = spans_width(&spans);
            put_spans(buf, (fr.xr() + 1).saturating_sub(w), y, &spans, w);
        }
        rule(buf, inner_x, y + 1, inner_w);
        y += 2;
    }
    // Hints on the last inner rows, centred; the last line is the lowest.
    let hy = bottom.saturating_sub(1);
    let lines = hint_lines(&view.hints, fr.content_w());
    for (i, line) in lines.iter().rev().enumerate() {
        let ly = hy.saturating_sub(u16::try_from(i).unwrap_or(u16::MAX));
        if ly <= y {
            break;
        }
        let w = spans_width(line);
        put_spans(buf, r.x + r.width.saturating_sub(w) / 2, ly, line, w);
        marks.hints_y = Some(hy);
    }
    // The message line, or the text entry, stands right above the hints.
    let hint_rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
    let msg_y = bottom.saturating_sub(3).min(hy.saturating_sub(hint_rows));
    if msg_y > y {
        if let Some((label, text)) = &extra.edit {
            let next = put(
                buf,
                fr.x0(),
                msg_y,
                label,
                theme::dim(),
                fr.content_w().saturating_sub(2),
            );
            let next = put(
                buf,
                next,
                msg_y,
                text,
                theme::bright(),
                (fr.xr() + 1).saturating_sub(next),
            );
            put(buf, next, msg_y, "▏", theme::bright(), 1);
        } else if let Some((text, style)) = &extra.msg {
            let text = trunc(text, fr.content_w().into());
            let w = width(&text);
            put(buf, r.x + r.width.saturating_sub(w) / 2, msg_y, &text, *style, w);
        }
    }
    // The last content row is five rows above the bottom border.
    let height = bottom.saturating_sub(4).saturating_sub(y);
    let area = Rect::new(inner_x, y, inner_w, height);
    body(buf, &fr, area, view, (extra.sel, extra.line), hits, marks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::view::tabs_of;

    /// The marks, hits and lines of a view drawn on a screen of the given width.
    fn drawn(w: u16, view: &View) -> (Marks, Vec<(Rect, Hit)>, Vec<String>) {
        drawn_with(w, view, &Extra::default())
    }

    fn drawn_with(w: u16, view: &View, extra: &Extra) -> (Marks, Vec<(Rect, Hit)>, Vec<String>) {
        let screen = Rect::new(0, 0, w, 30);
        let mut buf = Buffer::empty(screen);
        let (mut marks, mut hits) = (Marks::default(), Vec::new());
        render(&mut buf, screen, "Title", view, extra, &mut hits, &mut marks);
        let line = |y| (0..w).map(|x| buf[(x, y)].symbol()).collect();
        (marks, hits, (0..30).map(line).collect())
    }

    #[test]
    fn the_active_tab_stays_visible_in_a_narrow_window() {
        let names = ["first tab name", "second tab name", "third tab name"];
        let view = View {
            tabs: tabs_of(&[names, names].concat()),
            tab: 5,
            ..View::default()
        };
        let (_, hits, lines) = drawn(50, &view);
        let tab = hits.iter().find(|(_, hit)| *hit == Hit::Tab(5)).expect("hit");
        let shown = lines[usize::from(tab.0.y)].chars().skip(tab.0.x.into());
        assert_eq!(shown.take(tab.0.width.into()).collect::<String>(), names[2]);
        assert!(!hits.iter().any(|(_, hit)| *hit == Hit::Tab(0)));
    }

    #[test]
    fn the_window_is_the_same_with_and_without_tabs() {
        let tabbed = View {
            tabs: tabs_of(&["one", "two"]),
            ..View::default()
        };
        let plain = drawn(100, &View::default()).0.win;
        assert!(plain.is_some());
        assert_eq!(drawn(100, &tabbed).0.win, plain);
    }

    #[test]
    fn hints_are_centred_at_the_bottom() {
        let view = View {
            hints: crate::draw::view::hints(&[("Enter", "open"), ("Esc", "back")]),
            ..View::default()
        };
        let (marks, _, lines) = drawn(100, &view);
        let (win, hy) = (marks.win.expect("window"), marks.hints_y.expect("hints row"));
        let line: Vec<char> = lines[usize::from(hy)].chars().collect();
        let first = line.iter().position(|c| *c == 'E').expect("first hint");
        let last = line.iter().rposition(|c| *c != ' ' && *c != '│').expect("last hint");
        let (left, right) = (first - usize::from(win.x), usize::from(win.right()) - 1 - last);
        assert!(left.abs_diff(right) <= 1);
        assert_eq!(hy, win.bottom() - 2);
    }

    fn search_view() -> View {
        View {
            search: true,
            filter: Some(("f".into(), "all".into())),
            hints: crate::draw::view::hints(&[("Esc", "back")]),
            ..View::default()
        }
    }

    #[test]
    fn the_search_row_shows_the_hint_the_query_and_the_filter() {
        let (marks, _, lines) = drawn(100, &search_view());
        let row = marks.win.expect("window").y + 2;
        let line = &lines[usize::from(row)];
        assert!(line.contains(&t("common.search_hint")));
        assert!(line.contains("f all"));
        assert!(lines[usize::from(row) + 1].contains('─'));
        let extra = Extra {
            search: ("desk".into(), true),
            ..Extra::default()
        };
        let line = drawn_with(100, &search_view(), &extra).2[usize::from(row)].clone();
        assert!(line.contains("/ desk▏") && !line.contains(&t("common.search_hint")));
    }

    #[test]
    fn the_message_is_centred_and_the_entry_has_a_label_and_cursor() {
        let msg = Some(("again to confirm".to_owned(), Style::default()));
        let (marks, _, lines) = drawn_with(
            100,
            &search_view(),
            &Extra {
                msg,
                ..Extra::default()
            },
        );
        let (win, hy) = (marks.win.expect("window"), marks.hints_y.expect("hints"));
        let line: Vec<char> = lines[usize::from(hy) - 2].chars().collect();
        let first = line.iter().position(|c| *c == 'a').expect("start");
        let last = line.iter().rposition(|c| *c == 'm').expect("end");
        assert!((first - usize::from(win.x)).abs_diff(usize::from(win.right()) - 1 - last) <= 1);
        let edit = Some(("Name: ".to_owned(), "abc".to_owned()));
        let (_, _, lines) = drawn_with(
            100,
            &search_view(),
            &Extra {
                edit,
                ..Extra::default()
            },
        );
        assert!(lines[usize::from(hy) - 2].contains("Name: abc▏"));
    }
}
