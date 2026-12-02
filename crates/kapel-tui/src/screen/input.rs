//! Keys of the screen when no window is open (R-121).

use crate::app::App;
use ratatui::crossterm::event::KeyEvent;

/// A key with no window open; its handling comes in a later unit.
pub fn key(_app: &mut App, _key: KeyEvent) {}
