//! Connect page: the page dispatches by tab to devices and harnesses (R-120).

pub mod devices;
pub mod harnesses;

use crate::app::{App, EditKind};
use crate::draw::view::View;
use crate::pages::{PageImpl, Win};
use ratatui::crossterm::event::KeyEvent;
use std::any::type_name;

/// The implementation of a tab with its name; the tabs are Devices and IDE.
fn tab(index: usize) -> (&'static dyn PageImpl, &'static str) {
    match index {
        0 => (&devices::Devices, type_name::<devices::Devices>()),
        _ => (&harnesses::Harnesses, type_name::<harnesses::Harnesses>()),
    }
}

/// The page.
pub struct Connect;

impl PageImpl for Connect {
    fn crumb(&self, app: &App, win: &Win, top: bool) -> String {
        tab(win.tab).0.crumb(app, win, top)
    }

    fn view(&self, app: &App, win: &Win) -> View {
        tab(win.tab).0.view(app, win)
    }

    fn enter(&self, app: &mut App, win: &Win) {
        tab(win.tab).0.enter(app, win);
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        tab(win.tab).0.action(app, win, key);
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        tab(win.tab).0.form_key(app, win, key)
    }

    fn commit_edit(&self, app: &mut App, win: &Win, kind: EditKind, text: &str) {
        tab(win.tab).0.commit_edit(app, win, kind, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_its_own_stub() {
        assert_ne!(tab(0).1, tab(1).1);
    }
}
