//! The page of one work: title, state, section path, owner's word, attempt and journal; removal, postponing, the word, remarks and violation reports (R-127, R-087).

use crate::app::{App, Edit, EditKind};
use crate::data::Refusal;
use crate::data::card::{Section, Work as Item, WorkState};
use crate::draw::rows::{kv, kv_styled};
use crate::draw::view::{View, hints};
use crate::pages::stallline::slot_reason;
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

mod attempt;
mod finished;
mod journal;

/// The entry kind of a violation report: this page has no use of its own for it.
const VIOLATION: EditKind = EditKind::UsageAction;

/// The name of a state.
fn label(state: WorkState) -> String {
    t(match state {
        WorkState::Active => "card.work_active",
        WorkState::Waiting => "card.work_waiting",
        WorkState::Stuck => "card.work_stuck",
        WorkState::WaitsAnswer => "card.work_waits_answer",
        WorkState::WaitsRun => "card.work_waits_run",
        WorkState::Removed => "card.work_removed",
        WorkState::Postponed => "card.work_postponed",
        WorkState::New => "card.work_new",
    })
}

/// The name of a state, with the reason of the wait for a slot in parentheses when there is one.
fn state_text(state: WorkState, wait: Option<&str>) -> String {
    match wait {
        Some(reason) => format!("{} ({})", label(state), slot_reason(reason)),
        None => label(state),
    }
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
            return match finished::find(app, project, work) {
                Some(done) => finished::view(app, project, &done),
                None => View::default(),
            };
        };
        let word = match &found.note {
            Some(note) => kv(&t("card.detail_word"), note),
            None => kv_styled(&t("card.detail_word"), t("card.detail_no_word"), theme::dim()),
        };
        let mut rows = vec![
            kv(&t("card.detail_title"), &found.title),
            kv(&t("card.detail_state"), state_text(found.state, found.wait.as_deref())),
            kv(&t("card.detail_path"), path),
            word,
        ];
        let current = app.source.attempt(project, work);
        rows.extend(current.iter().flat_map(attempt::lines));
        let events = app.source.unit_journal(project, work);
        rows.extend(events.iter().flat_map(journal::lines));
        View {
            rows,
            hints: hints(&[
                ("s", &t("card.hint_remove")),
                ("d", &t("card.hint_postpone")),
                ("o", &t("card.hint_word")),
                ("n", &t("card.hint_remark")),
                ("x", &t("card.hint_violation")),
                ("Enter", &t("card.hint_attempt")),
                ("Esc", &t("card.hint_back")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if let Page::Work { project, work } = &win.page {
            let (project, unit) = (project.clone(), work.clone());
            app.open(Page::Attempt { project, unit });
        }
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        let Page::Work { project, work } = &win.page else {
            return;
        };
        if key == 'x' {
            return enter_text(app, VIOLATION, "card.detail_violation_entry");
        }
        if finished::find(app, project, work).is_some() {
            return;
        }
        let state = match key {
            'o' => return enter_text(app, EditKind::Override, "card.detail_word_entry"),
            'n' => return enter_text(app, EditKind::Remark, "card.detail_remark_entry"),
            's' => WorkState::Removed,
            'd' => WorkState::Postponed,
            _ => return,
        };
        match app.source.set_work_state(project, work, state) {
            Ok(()) => app.say(fill("card.detail_changed", &[("state", &label(state))])),
            Err(_) => app.say(t("card.detail_refused")),
        }
    }

    fn commit_edit(&self, app: &mut App, win: &Win, kind: EditKind, text: &str) {
        let Page::Work { project, work } = &win.page else {
            return;
        };
        let text = text.trim();
        if kind == VIOLATION {
            return report(app, project, work, text);
        }
        if text.is_empty() {
            return;
        }
        match kind {
            EditKind::Override => match app.source.set_owner_word(project, work, text) {
                Ok(()) => app.say(t("card.detail_word_saved")),
                Err(_) => app.say(t("card.detail_word_refused")),
            },
            EditKind::Remark => match app.source.add_remark(project, work, text) {
                Ok(()) => {
                    app.back();
                    app.say(t("card.detail_remark_added"));
                }
                Err(_) => app.say(t("card.detail_remark_refused")),
            },
            EditKind::NewFolder | EditKind::Limit | EditKind::RoleModel | EditKind::UsageAction => {}
        }
    }
}

/// Reports the entry `<rule id> <what happened>` about this unit.
fn report(app: &mut App, project: &str, unit: &str, entry: &str) {
    let parts = entry.split_once(char::is_whitespace);
    let Some((rule, text)) = parts.map(|(rule, text)| (rule, text.trim_start())) else {
        return app.say(t("card.detail_violation_usage"));
    };
    match app.source.report_violation(project, rule, unit, text) {
        Ok(()) => app.say(t("card.detail_violation_sent")),
        Err(Refusal::Said(why)) => app.say(why),
        Err(_) => app.say(t("card.detail_violation_refused")),
    }
}

/// Starts an empty text entry under the label with this key.
fn enter_text(app: &mut App, kind: EditKind, label: &str) {
    app.edit = Some(Edit {
        kind,
        label: label.to_owned(),
        text: String::new(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, render_text, sample_app};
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
    fn up_and_down_scroll_to_the_journal_below_the_fields() {
        let mut app = sample_app();
        app.project_page("crm-sync", 2);
        app.open(Page::Work {
            project: "crm-sync".to_owned(),
            work: "deals-report".to_owned(),
        });
        let last = t("processes.unit_journal_older");
        let first = render_text(&mut app, 100, 20);
        assert!(first.contains("Deals report") && !first.contains(&last), "{first}");
        let below = app.win().map(|w| crate::pages::implementation(&w.page).view(&app, w));
        let steps = below.map_or(0, |v| v.rows.len() - 1);
        press(&mut app, &vec![KeyCode::Down; steps]);
        let end = render_text(&mut app, 100, 20);
        assert!(end.contains(&last), "{end}");
        press(&mut app, &vec![KeyCode::Up; steps]);
        assert_eq!(render_text(&mut app, 100, 20), first);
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

    /// Presses the key of a text entry, types the text and confirms it.
    fn typed(app: &mut App, key: char, text: &str) {
        press(app, &[KeyCode::Char(key)]);
        press(app, &text.chars().map(KeyCode::Char).collect::<Vec<_>>());
        press(app, &[KeyCode::Enter]);
    }

    #[test]
    fn the_owner_word_shows_on_the_page_after_its_entry() {
        let mut app = opened();
        typed(&mut app, 'o', "keep");
        assert_eq!(app.toast, Some(t("card.detail_word_saved")));
        assert_eq!(shown(&app)[3][1], "keep");
        typed(&mut app, 'o', "  ");
        assert_eq!(shown(&app)[3][1], "keep");
    }

    #[test]
    fn a_remark_becomes_a_new_work_in_the_same_section_and_goes_back() {
        let mut app = opened();
        typed(&mut app, 'n', "Retry delivery");
        assert_eq!(app.toast, Some(t("card.detail_remark_added")));
        assert!(matches!(app.win().map(|w| &w.page), Some(Page::Project(_))));
        let tree = shown(&app);
        assert_eq!(tree[3], ["Contact channels".to_owned(), t("card.work_active")]);
        assert_eq!(tree[4], ["Retry delivery".to_owned(), t("card.work_new")]);
        // The next part follows, so the new work stayed inside the section.
        assert_eq!(tree[5][0], "Reports");
    }

    #[test]
    fn enter_opens_the_attempt_page_of_a_live_work_and_shows_the_hint() {
        let mut app = opened();
        let hint = t("card.hint_attempt");
        assert!(render_text(&mut app, 100, 20).contains(&hint));
        press(&mut app, &[KeyCode::Enter]);
        let page = app.win().map(|w| w.page.clone());
        let unit = "contact-channels".to_owned();
        assert_eq!(
            page,
            Some(Page::Attempt {
                project: "crm-sync".to_owned(),
                unit
            })
        );
        press(&mut app, &[KeyCode::Esc]);
        assert!(matches!(app.win().map(|w| &w.page), Some(Page::Work { .. })));
    }

    #[test]
    fn a_finished_work_ignores_the_state_and_text_keys() {
        let mut app = sample_app();
        let before = app.source.structure("shop-bot");
        app.open(Page::Work {
            project: "shop-bot".to_owned(),
            work: "U-11".to_owned(),
        });
        press(
            &mut app,
            &[
                KeyCode::Char('s'),
                KeyCode::Char('d'),
                KeyCode::Char('o'),
                KeyCode::Char('n'),
            ],
        );
        assert!(app.toast.is_none() && app.edit.is_none());
        assert_eq!(app.source.structure("shop-bot"), before);
    }

    #[test]
    fn the_state_carries_the_wait_reason_only_when_there_is_one() {
        crate::text::set_lang(crate::text::Lang::En);
        assert_eq!(state_text(WorkState::WaitsRun, None), "waits for a run");
        assert_eq!(
            state_text(WorkState::WaitsRun, Some("busy")),
            "waits for a run (all devices busy)"
        );
    }
}
