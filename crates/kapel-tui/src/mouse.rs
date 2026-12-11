//! The mouse: a click on a drawn place and the wheel (R-121, R-123).

use crate::app::App;
use crate::draw::hit::Hit;
use crate::pages::{Page, Win, implementation};
use crate::screen::{home, slash};
use ratatui::crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Position;

impl App {
    /// One mouse event over the last drawn frame.
    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.armed = self.confirm.take();
                self.toast = None;
                let at = Position::new(mouse.column, mouse.row);
                // The place drawn last lies on top.
                if let Some(&(_, hit)) = self.hits.iter().rev().find(|(r, _)| r.contains(at)) {
                    self.click(hit);
                }
            }
            MouseEventKind::ScrollUp => self.wheel(true),
            MouseEventKind::ScrollDown => self.wheel(false),
            _ => {}
        }
    }

    /// The wheel moves the selection of the window; without a window it scrolls.
    /// A window without rows has nothing to step over and stays as it is.
    fn wheel(&mut self, up: bool) {
        let Some(win) = self.win().cloned() else {
            self.scroll = if up {
                self.scroll + 3
            } else {
                self.scroll.saturating_sub(3)
            };
            return;
        };
        if self.scroll_line(if up { KeyCode::Up } else { KeyCode::Down }, win.line) {
            return;
        }
        let view = implementation(&win.page).view(self, &win);
        if view.rows.is_empty() {
            return;
        }
        let rows = view.nav_count();
        let step = if up { rows - 1 } else { 1 };
        if let Some(w) = self.win_mut() {
            w.sel = (w.sel.min(rows - 1) + step) % rows;
            w.line = 0;
        }
    }

    fn click(&mut self, hit: Hit) {
        match hit {
            Hit::Menu => self.go_home(),
            Hit::Place => self.open_switch(),
            Hit::Notices => self.go(Page::Notices),
            Hit::Prev => self.switch_session(-1),
            Hit::Next => self.switch_session(1),
            Hit::Close => self.back(),
            Hit::Tab(tab) => {
                if let Some(w) = self.win_mut() {
                    w.tab = tab;
                    w.sel = 0;
                    w.line = 0;
                }
            }
            Hit::Row(row) => {
                if let Some(win) = self.select_row(row) {
                    implementation(&win.page).row_click(self, &win, row);
                }
            }
            Hit::Answer(row, key) => {
                if let Some(win) = self.select_row(row) {
                    implementation(&win.page).action(self, &win, key);
                }
            }
            Hit::HomeRow(item) => {
                self.home_sel = item;
                home::open_item(self, item);
            }
            Hit::Slash(row) => {
                self.slash_sel = row;
                slash::run(self);
            }
        }
    }

    /// Selects a row of the top window and gives a copy of that window.
    fn select_row(&mut self, row: usize) -> Option<Win> {
        let w = self.win_mut()?;
        if w.sel != row {
            w.line = 0;
        }
        w.sel = row;
        Some(w.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;
    use ratatui::crossterm::event::KeyModifiers;

    #[test]
    fn the_wheel_does_nothing_in_a_window_without_rows() {
        let mut app = App::new(Box::new(Offline));
        app.go(Page::Device("missing".to_owned()));
        if let Some(w) = app.win_mut() {
            w.sel = 3;
        }
        for kind in [MouseEventKind::ScrollUp, MouseEventKind::ScrollDown] {
            app.handle_mouse(MouseEvent {
                kind,
                column: 0,
                row: 0,
                modifiers: KeyModifiers::NONE,
            });
            assert_eq!((app.win().map(|w| w.sel), app.scroll), (Some(3), 0));
        }
    }
}
