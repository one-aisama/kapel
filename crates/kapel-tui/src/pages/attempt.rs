//! The page of the attempt of a unit below a work: steps, selectable runs and tests (R-104).

use crate::app::App;
use crate::draw::rows::{Align, Table, blank, c, head, info, item, kv, text};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};

/// The page.
pub struct Attempt;

impl PageImpl for Attempt {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("processes.attempt_head")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Attempt { project, unit } = &win.page else {
            return View::default();
        };
        let Some(attempt) = app.source.attempt(project, unit) else {
            let rows = vec![text(t("processes.attempt_unknown"))];
            return View {
                rows,
                hints: hints(&[("Esc", &t("card.hint_back"))]),
                ..View::default()
            };
        };
        let number = attempt.attempt.map_or_else(
            || t("processes.attempt_head"),
            |n| fill("processes.attempt_head_number", &[("attempt", &n.to_string())]),
        );
        let mut rows = vec![kv(&number, attempt.status.unwrap_or_default())];
        rows.extend(attempt.steps.iter().map(|s| kv(&s.name, s.state.label())));
        rows.push(blank());
        let table = Table::new(&[], &[(10, Align::Left)], 10);
        for run in &attempt.runs {
            let outcome = run.outcome.clone().unwrap_or_default();
            let id = fill("processes.attempt_run", &[("run", &run.id)]);
            rows.push(item(vec![c(id), c(&run.state), c(outcome)]).t(&table));
        }
        if !attempt.tests.is_empty() {
            rows.push(head(t("processes.attempt_tests")));
            rows.extend(attempt.tests.iter().map(|x| info(vec![c(&x.name), c(x.state.label())])));
        }
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("processes.hint_select")),
                ("Enter", &t("processes.attempt_hint_run")),
                ("Esc", &t("card.hint_back")),
            ]),
            ..View::default()
        }
    }

    /// The selectable rows are the runs, in order.
    fn enter(&self, app: &mut App, win: &Win) {
        let Page::Attempt { project, unit } = &win.page else {
            return;
        };
        let attempt = app.source.attempt(project, unit);
        let run = attempt.and_then(|a| a.runs.into_iter().nth(win.sel));
        if let Some(run) = run {
            app.open(Page::Run {
                project: project.clone(),
                run: run.id,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::Kind;
    use crate::pages::processes::tests::drawn;
    use crate::shot::{press, sample_app};
    use crate::source::Offline;
    use ratatui::crossterm::event::KeyCode;

    fn page() -> Win {
        let (project, unit) = ("crm-sync".to_owned(), "deals-report".to_owned());
        Win::new(Page::Attempt { project, unit })
    }

    #[test]
    fn the_sample_attempt_is_shown_and_a_run_opens_on_enter() {
        let mut app = sample_app();
        let rows = Attempt.view(&app, &page()).rows;
        let shown = drawn(&rows);
        assert!(shown[0].ends_with(" waiting"), "{shown:?}");
        assert!(shown[2].ends_with(&crate::data::processes::attempt::StepState::Current.label()));
        assert!(shown[4].ends_with(" failed"), "{shown:?}");
        assert_eq!(rows.iter().filter(|r| r.kind == Kind::Item).count(), 2);
        app.open(page().page);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let top = app.win().map(|w| w.page.clone());
        let (project, run) = ("crm-sync".to_owned(), "298".to_owned());
        assert_eq!(top, Some(Page::Run { project, run }));
    }

    #[test]
    fn without_an_attempt_there_is_a_text_line() {
        let mut app = App::new(Box::new(Offline));
        let view = Attempt.view(&app, &page());
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].cells[0].text, t("processes.attempt_unknown"));
        app.open(page().page);
        press(&mut app, &[KeyCode::Enter]);
        assert!(matches!(app.win().map(|w| &w.page), Some(Page::Attempt { .. })));
    }
}
