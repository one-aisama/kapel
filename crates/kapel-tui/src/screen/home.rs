//! The home screen: a centred box with the menu, and a tip line (R-120).

use super::Lay;
use crate::app::App;
use crate::draw::hit::Hit;
use crate::draw::widgets::{fill, put, put_spans, width};
use crate::pages::Page;
use crate::pages::stallline::stall_line;
use crate::text::{fill as fill_text, t};
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::widgets::{Block, BorderType, Widget};

/// The menu: the key of the name, the command and the page it opens.
pub const MENU: [(&str, &str, Page); 7] = [
    ("shell.item_projects", "/project", Page::Projects),
    ("shell.item_sessions", "/sessions", Page::Sessions),
    ("shell.item_processes", "/processes", Page::Processes),
    ("shell.item_connect", "/connect", Page::Connect),
    ("shell.item_systems", "/system", Page::Systems),
    ("shell.item_settings", "/settings", Page::Settings),
    ("shell.item_exit", "/quit", Page::Quit),
];

/// Opens the page of the menu item at this place of the menu.
pub fn open_item(app: &mut App, index: usize) {
    if let Some((_, _, page)) = MENU.get(index) {
        app.go(page.clone());
    }
}

/// Draws the box and the tip; the commands form one column that ends at the right margin.
pub fn draw(buf: &mut Buffer, l: &Lay, app: &mut App) {
    // The box is inset three columns from the input box on each side.
    let (bx0, bx1) = (l.x0 + 3, l.x1.saturating_sub(3));
    let height = MENU.len() as u16 + 9;
    // Rows between the top line and the tip.
    let band = l.tip.saturating_sub(l.top + 2);
    let by = l.top + 1 + band.saturating_sub(height) / 2;
    let r = Rect::new(bx0, by, (bx1 + 1).saturating_sub(bx0), height.min(band));
    let block = Block::bordered().border_type(BorderType::Rounded);
    block.border_style(theme::faint()).render(r, buf);
    app.marks.home_box = Some(r);
    let (cx0, cx1) = (r.x + 3, r.right().saturating_sub(4));
    let tx = cx0 + 2;
    let room = cx1.saturating_sub(tx);
    let end = put(buf, tx, r.y + 2, &t("shell.name"), theme::bold(), room);
    put(buf, end + 2, r.y + 2, env!("CARGO_PKG_VERSION"), theme::dim(), 10);
    if let Some(stall) = app.source.stall() {
        put(buf, tx, r.y + 3, &stall_line(&stall), theme::accent(), room);
    }
    let count = app.source.notices().len();
    if app.waiting.is_some() {
        let line = match app.waiting.as_ref().and_then(|access| access.starting_secs()) {
            Some(secs) => fill_text("shell.core_starting", &[("secs", &secs.to_string())]),
            None if app.core_busy => t("shell.core_busy"),
            None => t("shell.no_core"),
        };
        put(buf, tx, r.y + 4, &line, theme::accent(), room);
        // The footer already shows the toast; the box shows it only when a confirm text took the footer.
        if let (Some(error), Some(_)) = (&app.toast, &app.confirm) {
            put(buf, tx, r.y + 5, error, theme::bright(), room);
        }
    } else if count > 0 {
        let line = format!("{}{count}", t("shell.notices"));
        put(buf, tx, r.y + 4, &line, theme::accent(), room);
        put(buf, tx, r.y + 5, &t("shell.notices_detail"), theme::dim(), room);
    } else {
        put(buf, tx, r.y + 4, &t("shell.no_notices"), theme::dim(), room);
    }
    let longest = MENU.iter().map(|(_, command, _)| width(command)).max().unwrap_or(0);
    let keys_x = cx1.saturating_sub(1 + longest);
    for (i, (name, command, _)) in MENU.iter().enumerate() {
        let y = r.y + 7 + i as u16;
        if y + 1 >= r.bottom() {
            break;
        }
        let selected = i == app.home_sel;
        let row = Rect::new(cx0, y, (cx1 + 1).saturating_sub(cx0), 1);
        let on = |style: Style| if selected { style.bg(theme::bar_color()) } else { style };
        if selected {
            fill(buf, row, theme::bar());
            put(buf, cx0, y, "›", on(theme::bright()), 1);
        }
        put(buf, tx, y, &t(name), on(theme::bold()), 24);
        put(buf, keys_x, y, command, on(theme::text()), width(command));
        app.marks.home_keys.push((y, keys_x, keys_x + width(command) - 1));
        app.hits.push((row, Hit::HomeRow(i)));
    }
    let tip = [(t("shell.tip"), theme::dim_bold()), (t("shell.tip_text"), theme::dim())];
    put_spans(buf, l.x0 + 1, l.tip, &tip, l.x1.saturating_sub(l.x0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::crossterm::event::{KeyCode, KeyEvent};

    fn frame(w: u16, h: u16) -> (App, Buffer) {
        let mut app = App::new(Box::new(Offline));
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, &mut app)).expect("frame");
        (app, terminal.backend().buffer().clone())
    }

    struct Stub;

    impl crate::nocore::CoreAccess for Stub {
        fn connect(&mut self) -> Option<Box<dyn crate::source::Source>> {
            None
        }
        fn start(&mut self) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn a_toast_while_a_core_is_awaited_shows_once() {
        let mut app = App::new(Box::new(Offline));
        app.waiting = Some(Box::new(Stub));
        app.toast = Some("the core did not start".to_string());
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, &mut app)).expect("frame");
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert_eq!(text.matches("the core did not start").count(), 1);
    }

    #[test]
    fn the_menu_is_in_order() {
        let (app, buf) = frame(160, 48);
        let text: String = buf.content().iter().map(|c| c.symbol()).collect();
        let at = MENU.map(|(name, command, _)| (text.find(&t(name)), text.find(command)));
        assert!(at.iter().all(|(name, command)| name.is_some() && command.is_some()));
        assert!(app.marks.home_keys.is_sorted() && at.is_sorted());
        assert!(text.contains(env!("CARGO_PKG_VERSION")) && text.contains(&t("shell.tip_text")));
    }

    #[test]
    fn the_box_is_centred_and_the_slashes_form_one_column() {
        for (w, h) in [(160, 48), (100, 30)] {
            let (app, buf) = frame(w, h);
            let r = app.marks.home_box.expect("box");
            assert_eq!(r.x, w - r.right());
            let keys = &app.marks.home_keys;
            assert_eq!(keys.len(), MENU.len());
            assert!(
                keys.iter()
                    .all(|&(y, x, _)| x == keys[0].1 && buf[(x, y)].symbol() == "/")
            );
            assert_eq!(keys.iter().map(|k| k.2).max(), Some(r.right() - 6));
        }
    }

    #[test]
    fn each_item_opens_its_page_by_enter() {
        for (i, (_, _, page)) in MENU.iter().enumerate() {
            let mut app = App::new(Box::new(Offline));
            for _ in 0..i {
                app.handle_key(KeyEvent::from(KeyCode::Down));
            }
            app.handle_key(KeyEvent::from(KeyCode::Enter));
            assert_eq!(app.win().map(|w| &w.page), Some(page));
        }
        let mut app = App::new(Box::new(Offline));
        app.handle_key(KeyEvent::from(KeyCode::Up));
        assert_eq!(app.home_sel, MENU.len() - 1);
        app.handle_key(KeyEvent::from(KeyCode::Esc));
        assert!(!app.home && app.win().is_none());
    }
}
