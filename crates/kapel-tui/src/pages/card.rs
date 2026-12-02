//! Project card: the page dispatches by tab to one module per tab (R-127).

pub mod info;
pub mod jobs;
pub mod sessions;
pub mod settings;
pub mod state;
pub mod structure;

use crate::app::{App, EditKind};
use crate::draw::view::View;
use crate::pages::{PageImpl, Win};
use ratatui::crossterm::event::KeyEvent;
use std::any::type_name;

/// The implementation of a tab with its name; the tabs are State, Sessions, Structure, Jobs, Information, Settings.
fn tab(index: usize) -> (&'static dyn PageImpl, &'static str) {
    match index {
        0 => (&state::State, type_name::<state::State>()),
        1 => (&sessions::Sessions, type_name::<sessions::Sessions>()),
        2 => (&structure::Structure, type_name::<structure::Structure>()),
        3 => (&jobs::Jobs, type_name::<jobs::Jobs>()),
        4 => (&info::Info, type_name::<info::Info>()),
        _ => (&settings::Settings, type_name::<settings::Settings>()),
    }
}

/// The page.
pub struct Card;

impl PageImpl for Card {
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
        let names: std::collections::BTreeSet<_> = (0..6).map(|i| tab(i).1).collect();
        assert_eq!(names.len(), 6);
    }
}
