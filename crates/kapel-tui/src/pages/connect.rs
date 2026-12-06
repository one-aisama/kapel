//! Connect page: the page dispatches by tab to devices and harnesses (R-120).

pub mod devices;
pub mod harnesses;
pub mod records;

use crate::app::{App, EditKind};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::t;
use ratatui::crossterm::event::KeyEvent;
use std::any::type_name;

/// The names of the tabs, in their order.
const NAMES: [&str; 3] = ["connect.tab_devices", "connect.tab_ide", "connect.tab_records"];

/// The implementation of a tab with its name; the tabs are Devices, IDE and Records.
fn tab(index: usize) -> (&'static dyn PageImpl, &'static str) {
    match index {
        0 => (&devices::Devices, type_name::<devices::Devices>()),
        1 => (&harnesses::Harnesses, type_name::<harnesses::Harnesses>()),
        _ => (&records::Records, type_name::<records::Records>()),
    }
}

/// The page.
pub struct Connect;

impl PageImpl for Connect {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("connect.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let inner = tab(win.tab).0.view(app, win);
        let hints = if inner.hints.is_empty() {
            hints(&[
                ("↑↓", &t("connect.hint_select")),
                ("←→", &t("connect.hint_tabs")),
                ("Enter", &t("connect.hint_open")),
                ("/", &t("connect.hint_search")),
                ("Esc", &t("connect.hint_close")),
            ])
        } else {
            inner.hints.clone()
        };
        View {
            tabs: NAMES.map(t).to_vec(),
            tab: win.tab,
            search: true,
            hints,
            ..inner
        }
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
    use crate::pages::Page;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn every_tab_has_its_own_module() {
        assert_ne!(tab(0).1, tab(1).1);
        assert_ne!(tab(1).1, tab(2).1);
    }

    #[test]
    fn the_arrows_switch_between_the_tabs_with_search_on_all() {
        let mut app = sample_app();
        app.go(Page::Connect);
        assert_eq!(app.title(), t("connect.crumb"));
        for index in [0, 1, 2] {
            let view = app.win().map(|w| Connect.view(&app, w)).unwrap_or_default();
            assert_eq!((view.tabs, view.tab), (NAMES.map(t).to_vec(), index));
            assert!(view.search);
            press(&mut app, &[KeyCode::Right]);
        }
    }
}
