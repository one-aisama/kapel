//! The screen: the home screen or the work area, the footer, the windows and help (R-120, R-129).

pub mod conversation;
pub mod footer;
pub mod help;
pub mod home;
pub mod input;
pub mod inputbox;
pub mod slash;
pub mod top;

use crate::app::App;
use crate::draw::modal::{self, Extra, Marks};
use crate::draw::view::fit;
use crate::draw::widgets::{fill, hint_spans, put, put_spans};
use crate::pages::{Page, Win, implementation, notices};
use crate::text::t;
use crate::theme;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Rows and columns of the screen. The top line, input box and footer span the same columns.
pub struct Lay {
    /// First and last column of the top line, input box and footer.
    pub x0: u16,
    pub x1: u16,
    pub top: u16,
    pub sess: u16,
    pub conv: Rect,
    pub tip: u16,
    pub input: Rect,
    pub foot: u16,
}

/// The layout of a terminal of this size.
pub fn layout(area: Rect) -> Lay {
    let (w, h) = (area.width, area.height);
    let (x0, x1, conv_y) = (2, w.saturating_sub(3), 5);
    let conv_w = x1.saturating_sub(x0 + 3);
    let conv_h = h.saturating_sub(9 + conv_y);
    Lay {
        x0,
        x1,
        top: 1,
        sess: 3,
        conv: Rect::new(x0 + 2, conv_y, conv_w, conv_h),
        tip: h.saturating_sub(8),
        input: Rect::new(x0, h.saturating_sub(6), (x1 + 1).saturating_sub(x0), 3),
        foot: h.saturating_sub(2),
    }
}

/// Draws one frame and records what a click on it means.
pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    theme::set(app.theme, app.bg);
    app.hits.clear();
    app.marks = Marks::default();
    let buf = f.buffer_mut();
    fill(buf, area, theme::base());
    if area.height < 20 || area.width < 60 {
        put(buf, 0, 0, &t("common.too_small"), theme::bright(), area.width);
        return;
    }
    let l = layout(area);
    top::draw(buf, &l, app);
    if !app.home {
        conversation::draw(buf, &l, app);
    } else if app.win().is_none() {
        home::draw(buf, &l, app);
    }
    inputbox::draw(buf, &l, app);
    slash::draw(buf, &l, app);
    // With no window open the message takes the place of the footer hints.
    match message(app).filter(|_| app.win().is_none()) {
        Some((text, style)) => {
            put(buf, l.x0, l.foot, &text, style, l.input.width);
        }
        None => {
            let hints = hint_spans(&footer::hints(app), true, "  │  ");
            put_spans(buf, l.x0, l.foot, &hints, l.input.width);
        }
    }
    if let Some(win) = app.win().cloned() {
        window(buf, area, app, &win);
    }
    help::draw(buf, area, app);
}

/// The confirm text, else the toast, each with its style.
fn message(app: &App) -> Option<(String, Style)> {
    let confirm = app.confirm.clone().map(|text| (text, theme::accent()));
    let toast = || app.toast.clone().map(|text| (text, theme::bright()));
    confirm.or_else(toast)
}

/// The window of the top page, with the confirm text or the toast as its message line.
fn window(buf: &mut Buffer, area: Rect, app: &mut App, win: &Win) {
    let sel = match win.page {
        Page::Notices => notices::follow(app, win),
        _ => win.sel,
    };
    let win = &Win { sel, ..win.clone() };
    let mut view = implementation(&win.page).view(app, win);
    fit(&mut view.rows);
    fit(&mut view.panel);
    let extra = Extra {
        sel: win.sel,
        line: win.line,
        search: (win.query.clone(), win.searching),
        msg: message(app),
        edit: app.edit.as_ref().map(|e| (t(&e.label), e.text.clone())),
    };
    let title = app.title();
    modal::render(buf, area, &title, &view, &extra, &mut app.hits, &mut app.marks);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::hit::Hit;
    use crate::pages::Page;
    use crate::source::Offline;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    #[test]
    fn the_top_line_ends_at_the_input_box_edge() {
        let mut app = App::new(Box::new(Offline));
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| draw(f, &mut app)).expect("frame");
        let l = layout(Rect::new(0, 0, 160, 48));
        let buf = terminal.backend().buffer();
        let line: String = (0..l.input.right()).map(|x| buf[(x, l.top)].symbol()).collect();
        assert!(line.contains(&t("shell.no_session")) && line.ends_with(&t("shell.menu")));
        let menu = app.hits.iter().find(|(_, hit)| *hit == Hit::Menu).expect("hit").0;
        assert_eq!(menu.right(), l.input.right());
        assert!((l.input.right()..160).all(|x| buf[(x, l.top)].symbol() == " "));
    }

    #[test]
    fn a_click_on_the_notifications_counter_opens_notices() {
        let mut app = App::new(Box::new(Offline));
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| draw(f, &mut app)).expect("frame");
        let counter = app.hits.iter().find(|(_, hit)| *hit == Hit::Notices).expect("hit").0;
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: counter.right() - 1,
            row: counter.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Notices));
    }

    #[test]
    fn a_small_terminal_shows_only_the_message() {
        let mut app = App::new(Box::new(Offline));
        app.hits.push((Rect::new(0, 0, 1, 1), Hit::Menu));
        let mut terminal = Terminal::new(TestBackend::new(40, 10)).expect("terminal");
        terminal.draw(|f| draw(f, &mut app)).expect("frame");
        let cells = terminal.backend().buffer().content();
        let text: String = cells.iter().map(|c| c.symbol()).collect();
        assert_eq!(text.trim_end(), t("common.too_small"));
        assert!(app.hits.is_empty());
    }
}
