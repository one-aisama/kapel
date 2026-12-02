//! Keys of the screen when no window is open (R-121).

use super::{Lay, home};
use crate::app::App;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// A key with no window open; so far only the home menu takes keys.
pub fn key(app: &mut App, key: KeyEvent) {
    if !app.home || !app.input.is_empty() {
        return;
    }
    let items = home::MENU.len();
    match key.code {
        KeyCode::Up => app.home_sel = (app.home_sel + items - 1) % items,
        KeyCode::Down => app.home_sel = (app.home_sel + 1) % items,
        KeyCode::Enter => home::open_item(app, app.home_sel),
        KeyCode::Esc => app.home = false,
        _ => {}
    }
}

/// Draws the input box; its content comes in a later unit.
pub fn draw_box(_buf: &mut Buffer, _l: &Lay, _app: &App) {}
