//! The page of one work: its title, state, section path and owner's word; the work is removed or postponed here (R-127).

use crate::app::App;
use crate::data::card::{Section, Work as Item, WorkState};
use crate::draw::rows::{kv, kv_styled};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The name of a state.
fn label(state: WorkState) -> String {
    t(match state {
        WorkState::Active => "card.work_active",
        WorkState::Waiting => "card.work_waiting",
        WorkState::Removed => "card.work_removed",
        WorkState::Postponed => "card.work_postponed",
        WorkState::New => "card.work_new",
    })
}

/// The work with this id and the titles of the sections that lead to it.
fn find<'a>(sections: &'a [Section], id: &str) -> Option<(String, &'a Item)> {
    sections.iter().find_map(|section| {
        if let Some(work) = section.works.iter().find(|w| w.id == id) {
            return Some((section.title.clone(), work));
        }
        let (below, work) = find(&section.sections, id)?;
        Some((format!("{} › {below}", section.title), work))
    })
}

/// The page.
pub struct Work;

impl PageImpl for Work {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("card.detail_crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Work { project, work } = &win.page else {
            return View::default();
        };
        let structure = app.source.structure(project);
        let Some((path, found)) = find(&structure.parts, work) else {
            return View::default();
        };
        let word = match &found.note {
            Some(note) => kv(&t("card.detail_word"), note),
            None => kv_styled(&t("card.detail_word"), t("card.detail_no_word"), theme::dim()),
        };
        View {
            rows: vec![
                kv(&t("card.detail_title"), &found.title),
                kv(&t("card.detail_state"), label(found.state)),
                kv(&t("card.detail_path"), path),
                word,
            ],
            hints: hints(&[
                ("s", &t("card.hint_remove")),
                ("d", &t("card.hint_postpone")),
                ("Esc", &t("card.hint_back")),
            ]),
            ..View::default()
        }
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        let Page::Work { project, work } = &win.page else {
            return;
        };
        let state = match key {
            's' => WorkState::Removed,
            'd' => WorkState::Postponed,
            _ => return,
        };
        match app.source.set_work_state(project, work, state) {
            Ok(()) => app.say(fill("card.detail_changed", &[("state", &label(state))])),
            Err(_) => app.say(t("card.detail_refused")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// The page of the only work of the Channels section, opened from the Structure tab.
    fn opened() -> App {
        let mut app = sample_app();
        app.project_page("crm-sync", 2);
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        app
    }

    /// The texts of the rows of the top window, row by row.
    fn shown(app: &App) -> Vec<Vec<String>> {
        let page = |w: &Win| crate::pages::implementation(&w.page).view(app, w);
        let rows = app.win().map(page).unwrap_or_default().rows;
        let texts = rows.into_iter().map(|r| r.cells.into_iter().map(|c| c.text).collect());
        texts.collect()
    }

    #[test]
    fn the_page_shows_title_state_path_and_owner_word() {
        let mut app = opened();
        let values = |app: &App| shown(app).into_iter().map(|r| r[1].clone()).collect::<Vec<_>>();
        let (title, state) = ("Contact channels", t("card.work_active"));
        let path = "Contacts › Channels";
        assert_eq!(values(&app), [title, &state, path, &t("card.detail_no_word")]);
        let set = app.source.set_owner_word("crm-sync", "contact-channels", "keep");
        assert_eq!(set, Ok(()));
        assert_eq!(values(&app)[3], "keep");
    }

    #[test]
    fn each_action_changes_the_structure_shown_after_it() {
        for (key, state) in [('s', "card.work_removed"), ('d', "card.work_postponed")] {
            let mut app = opened();
            press(&mut app, &[KeyCode::Char(key)]);
            let said = fill("card.detail_changed", &[("state", &t(state))]);
            assert_eq!(app.toast, Some(said));
            assert_eq!(shown(&app)[1][1], t(state));
            press(&mut app, &[KeyCode::Esc]);
            let tree = shown(&app);
            // The part, its two sub-parts, then the work: no live work is left above it.
            assert_eq!(tree[2], ["Channels".to_owned(), t("card.part_empty")]);
            assert_eq!(tree[3], ["Contact channels".to_owned(), t(state)]);
            assert_eq!(tree[0][1], t("card.part_empty"));
        }
    }
}
