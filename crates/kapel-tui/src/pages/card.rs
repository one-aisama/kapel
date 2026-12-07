//! Project card: the page dispatches by tab to one module per tab (R-127).

pub mod info;
pub mod jobs;
pub mod journal;
pub mod linkpick;
pub mod sessions;
pub mod settings;
pub mod state;
pub mod structure;

use crate::app::{App, EditKind};
use crate::data::projects::ProjectState;
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use ratatui::crossterm::event::KeyEvent;
use std::any::type_name;

/// The names of the tabs, in their order.
const NAMES: [&str; 7] = [
    "card.tab_state",
    "card.tab_sessions",
    "card.tab_structure",
    "card.tab_jobs",
    "card.tab_info",
    "card.tab_settings",
    "card.tab_journal",
];

type Hints = &'static [(&'static str, &'static str)];

/// The keys of every tab before the common ones: a key and the key of its word.
const OWN_HINTS: [Hints; 7] = [
    &[("↑↓", "card.hint_scroll")],
    &[("↑↓", "card.hint_select"), ("Enter", "card.hint_session")],
    &[
        ("↑↓", "card.hint_select"),
        ("Enter", "card.hint_work"),
        ("v", "card.hint_view"),
    ],
    &[("↑↓", "card.hint_select"), ("Enter", "card.hint_job")],
    &[("↑↓", "card.hint_scroll")],
    &[
        ("Enter", "card.hint_system"),
        ("m", "card.hint_model"),
        ("e", "card.hint_effort"),
        ("c", "card.hint_links"),
    ],
    &[("↑↓", "card.hint_select"), ("Enter", "card.hint_not_helped")],
];

/// The keys that work on every tab.
const COMMON_HINTS: Hints = &[
    ("←→", "card.hint_tabs"),
    ("a", "card.hint_archive"),
    ("Esc", "card.hint_back"),
];

/// The implementation of a tab with its name; the tabs are State, Sessions, Structure, Jobs, Information, Settings, Journal.
fn tab(index: usize) -> (&'static dyn PageImpl, &'static str) {
    match index {
        0 => (&state::State, type_name::<state::State>()),
        1 => (&sessions::Sessions, type_name::<sessions::Sessions>()),
        2 => (&structure::Structure, type_name::<structure::Structure>()),
        3 => (&jobs::Jobs, type_name::<jobs::Jobs>()),
        4 => (&info::Info, type_name::<info::Info>()),
        5 => (&settings::Settings, type_name::<settings::Settings>()),
        _ => (&journal::Journal, type_name::<journal::Journal>()),
    }
}

/// Archives the project on the second press and leaves its card.
fn archive(app: &mut App, name: &str) {
    if !app.dangerous("card.confirm_archive") {
        return;
    }
    match app.source.archive_project(name) {
        Ok(()) => {
            app.back();
            app.say(fill("card.archived", &[("name", name)]));
        }
        Err(_) => app.say(t("card.archive_refused")),
    }
}

/// Whether the source holds the project with this name as archived.
fn is_archived(app: &App, name: &str) -> bool {
    let rows = app.source.projects();
    rows.iter().any(|p| p.name == name && p.state == ProjectState::Archived)
}

/// Returns the archived project at once and stays on its card.
fn bring_back(app: &mut App, name: &str) {
    match app.source.return_project(name) {
        Ok(()) => app.say(fill("card.returned", &[("name", name)])),
        Err(_) => app.say(t("card.return_refused")),
    }
}

/// The page.
pub struct Card;

impl PageImpl for Card {
    fn crumb(&self, _app: &App, win: &Win, top: bool) -> String {
        let Page::Project(name) = &win.page else {
            return String::new();
        };
        // The top window shows its tab in the tab row.
        if top {
            return name.clone();
        }
        format!("{name} › {}", t(NAMES[win.tab % NAMES.len()]))
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let own = OWN_HINTS[win.tab % OWN_HINTS.len()].iter();
        let archived = matches!(&win.page, Page::Project(name) if is_archived(app, name));
        let words: Vec<_> = own
            .chain(COMMON_HINTS)
            .map(|&(key, word)| match word {
                "card.hint_archive" if archived => (key, t("card.hint_return")),
                _ => (key, t(word)),
            })
            .collect();
        let pairs: Vec<_> = words.iter().map(|(key, word)| (*key, word.as_str())).collect();
        View {
            tabs: NAMES.map(t).to_vec(),
            tab: win.tab,
            hints: hints(&pairs),
            ..tab(win.tab).0.view(app, win)
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        tab(win.tab).0.enter(app, win);
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        match &win.page {
            Page::Project(name) if key == 'a' && is_archived(app, name) => bring_back(app, name),
            Page::Project(name) if key == 'a' => archive(app, name),
            _ => tab(win.tab).0.action(app, win, key),
        }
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
    use crate::shot::{press, render_grid, sample_app};
    use crate::text::{Lang, set_lang};
    use ratatui::crossterm::event::KeyCode;

    fn card() -> App {
        let mut app = sample_app();
        app.project_page("crm-sync", 0);
        app
    }

    fn view_of(app: &App) -> View {
        app.win().map(|w| Card.view(app, w)).unwrap_or_default()
    }

    #[test]
    fn the_tabs_have_their_names_in_order() {
        set_lang(Lang::En);
        let names = [
            "State",
            "Sessions",
            "Structure",
            "Jobs",
            "Information",
            "Settings",
            "Journal",
        ];
        assert_eq!(view_of(&card()).tabs, names);
    }

    #[test]
    fn the_crumb_names_the_tab_only_below_the_top() {
        let mut app = card();
        press(&mut app, &[KeyCode::Right]);
        let projects = t("projects.crumb");
        assert_eq!(app.title(), format!("{projects} › crm-sync"));
        app.open(Page::Settings);
        let below = format!("{projects} › crm-sync › {}", t(NAMES[1]));
        assert!(app.title().starts_with(&below), "{}", app.title());
    }

    #[test]
    fn switching_all_tabs_keeps_the_window_and_changes_the_hints() {
        let mut app = card();
        render_grid(&mut app, 160, 48);
        let first = app.marks.win;
        assert!(first.is_some());
        for index in 1..=NAMES.len() {
            press(&mut app, &[KeyCode::Right]);
            render_grid(&mut app, 160, 48);
            assert_eq!(app.marks.win, first);
            let view = view_of(&app);
            assert_eq!(view.tab, index % NAMES.len());
            let own = OWN_HINTS[view.tab].len();
            assert_eq!(view.hints.len(), own + COMMON_HINTS.len());
            assert_eq!(view.hints[own - 1].1, t(OWN_HINTS[view.tab][own - 1].1));
        }
    }

    #[test]
    fn archive_needs_two_presses_and_goes_back() {
        let mut app = card();
        let state = |app: &App| app.source.projects()[1].state;
        press(&mut app, &[KeyCode::Char('a')]);
        assert_eq!(app.confirm, Some(t("card.confirm_archive")));
        assert_eq!(state(&app), ProjectState::Active);
        press(&mut app, &[KeyCode::Char('a')]);
        assert_eq!(state(&app), ProjectState::Archived);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Projects));
    }

    #[test]
    fn an_archived_card_hints_the_return_and_one_press_returns() {
        let mut app = card();
        let word = |app: &App| {
            let hints = view_of(app).hints;
            hints.into_iter().find(|h| h.0 == "a").map(|h| h.1)
        };
        assert_eq!(word(&app), Some(t("card.hint_archive")));
        assert_eq!(app.source.archive_project("crm-sync"), Ok(()));
        assert_ne!(t("card.hint_return"), t("card.hint_archive"));
        assert_eq!(word(&app), Some(t("card.hint_return")));
        press(&mut app, &[KeyCode::Char('a')]);
        assert_eq!(app.source.projects()[1].state, ProjectState::Active);
        assert_eq!(word(&app), Some(t("card.hint_archive")));
    }

    #[test]
    fn every_tab_has_its_own_stub() {
        let names: std::collections::BTreeSet<_> = (0..7).map(|i| tab(i).1).collect();
        assert_eq!(names.len(), 7);
    }
}
