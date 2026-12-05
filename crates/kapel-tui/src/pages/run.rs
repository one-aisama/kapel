//! The page of one run below a job: unit, attempt, device, state and the tests (R-104).

use crate::app::App;
use crate::draw::rows::text;
use crate::draw::view::{View, hints};
use crate::pages::processes::run::lines;
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};

/// The page.
pub struct Run;

impl PageImpl for Run {
    fn crumb(&self, _app: &App, win: &Win, _top: bool) -> String {
        match &win.page {
            Page::Run { run, .. } => fill("processes.run_crumb", &[("run", run)]),
            _ => String::new(),
        }
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Run { project, run } = &win.page else {
            return View::default();
        };
        let rows = match app.source.run_details(project, run) {
            Some(details) => lines(&details),
            None => vec![text(t("processes.run_unknown"))],
        };
        View {
            rows,
            hints: hints(&[("Esc", &t("card.hint_back"))]),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::processes::tests::drawn;
    use crate::shot::sample_app;
    use crate::source::Offline;

    fn page(run: &str) -> Win {
        let (project, run) = ("shop-bot".to_owned(), run.to_owned());
        Win::new(Page::Run { project, run })
    }

    #[test]
    fn the_sample_run_is_shown_and_an_unknown_run_is_a_text_line() {
        let app = sample_app();
        let win = page("209");
        assert_eq!(
            Run.crumb(&app, &win, true),
            fill("processes.run_crumb", &[("run", "209")])
        );
        let view = Run.view(&app, &win);
        let shown = drawn(&view.rows);
        assert!(shown[2].ends_with(" running"), "{shown:?}");
        assert!(
            shown[4].ends_with(&crate::data::processes::run::TestState::Running.label()),
            "{shown:?}"
        );
        assert!(!view.small);
        let stub = App::new(Box::new(Offline));
        let view = Run.view(&stub, &page("nowhere"));
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].cells[0].text, t("processes.run_unknown"));
        assert!(!view.small);
    }
}
