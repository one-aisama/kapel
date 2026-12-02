//! Keys of the screen when no window is open (R-121).

use super::Lay;
use crate::app::App;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyEvent;

/// A key with no window open; its handling comes in a later unit.
pub fn key(_app: &mut App, _key: KeyEvent) {}

/// Draws the input box; its content comes in a later unit.
pub fn draw_box(_buf: &mut Buffer, _l: &Lay, _app: &App) {}
