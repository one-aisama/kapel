//! The page of a finished work: title, state, finish date, merge commit, full run, attempt and journal (R-050, R-127).

use super::{attempt, journal};
use crate::app::App;
use crate::data::card::{DoneWork, FullRun};
use crate::draw::rows::kv;
use crate::draw::view::{View, hints};
use crate::pages::card::structure::outcome_label;
use crate::text::t;

/// The finished work with this unit in the journal of the project.
pub(super) fn find(app: &App, project: &str, work: &str) -> Option<DoneWork> {
    let structure = app.source.structure(project);
    structure.done.into_iter().find(|d| d.unit == work)
}

/// The result of the full run with its number, or that none has run.
fn run_text(full_run: Option<FullRun>) -> String {
    let Some(taken) = full_run else {
        return t("card.detail_not_run");
    };
    let result = t(if taken.green {
        "card.detail_run_green"
    } else {
        "card.detail_run_red"
    });
    match taken.run {
        Some(run) => format!("{result}, #{run}"),
        None => format!("{result}, {}", t("card.detail_run_reused")),
    }
}

/// The page of the finished work: reporting a violation, opening the attempt and going back are offered.
pub(super) fn view(app: &App, project: &str, done: &DoneWork) -> View {
    let merged = app.source.merge_state(project).map(|m| m.merged);
    let found = merged.into_iter().flatten().find(|m| m.unit == done.unit);
    let commit = found
        .as_ref()
        .and_then(|m| m.commit.clone())
        .unwrap_or_else(|| t("card.detail_no_commit"));
    let mut rows = vec![
        kv(&t("card.detail_title"), &done.name),
        kv(&t("card.detail_state"), outcome_label(&done.outcome)),
        kv(&t("card.detail_finished"), &done.date),
        kv(&t("card.detail_merge"), commit),
    ];
    let run = found.map(|m| run_text(m.full_run));
    rows.extend(run.map(|text| kv(&t("card.detail_full_run"), text)));
    let current = app.source.attempt(project, &done.unit);
    rows.extend(current.iter().flat_map(attempt::lines));
    let events = app.source.unit_journal(project, &done.unit);
    rows.extend(events.iter().flat_map(journal::lines));
    View {
        rows,
        hints: hints(&[
            ("x", &t("card.hint_violation")),
            ("Enter", &t("card.hint_attempt")),
            ("Esc", &t("card.hint_back")),
        ]),
        ..View::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::{CardSource, MergeState, MergedWork, Structure};
    use crate::data::processes::ProcessSource;
    use crate::data::processes::journal::{JournalEntry, UnitJournal};
    use crate::pages::Page;
    use crate::shot::{press, render_text, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// A source with one finished work, its merge commit and a journal that has older events.
    struct Stub;

    impl CardSource for Stub {
        fn structure(&self, _: &str) -> Structure {
            let done = DoneWork {
                date: "01.12".into(),
                name: "Stub work".into(),
                unit: "U-1".into(),
                outcome: "merged".into(),
            };
            Structure {
                done: vec![done],
                ..Structure::default()
            }
        }

        fn merge_state(&self, _: &str) -> Option<MergeState> {
            let merged = MergedWork {
                unit: "U-1".into(),
                commit: Some("c0ffee1".into()),
                at: "01.12".into(),
                full_run: None,
            };
            Some(MergeState {
                merged: vec![merged],
                ..MergeState::default()
            })
        }
    }

    impl ProcessSource for Stub {
        fn unit_journal(&self, _: &str, _: &str) -> Option<UnitJournal> {
            let line = JournalEntry {
                time: "09:00".into(),
                kind: "run started".into(),
                role: "executor".into(),
                outcome: None,
                no_result_steps: Vec::new(),
            };
            Some(UnitJournal {
                lines: vec![line],
                older: true,
            })
        }
    }

    /// The texts of the second cells of the rows.
    fn values(view: &View) -> Vec<String> {
        view.rows
            .iter()
            .filter_map(|r| r.cells.get(1))
            .map(|c| c.text.clone())
            .collect()
    }

    #[test]
    fn a_finished_work_shows_its_date_and_merge_commit() {
        let app = sample_app();
        let done = find(&app, "shop-bot", "U-11").expect("the sample has this work");
        let shown = values(&view(&app, "shop-bot", &done));
        let expected = ["Message templates", &t("card.work_done"), "12.11", "a1f3c09"];
        assert_eq!(shown[..4], expected);
        assert_eq!(shown[4], format!("{}, #41", t("card.detail_run_green")));
        assert!(find(&app, "shop-bot", "deals-report").is_none());
    }

    #[test]
    fn without_a_merge_state_the_commit_is_a_dash() {
        let app = sample_app();
        let done = find(&app, "crm-sync", "U-8").expect("the sample has this work");
        let shown = view(&app, "crm-sync", &done);
        assert_eq!(values(&shown)[3], t("card.detail_no_commit"));
        assert_eq!(shown.hints.len(), 3);
    }

    #[test]
    fn a_postponed_work_shows_its_outcome_and_no_commit() {
        let app = sample_app();
        let mut done = find(&app, "crm-sync", "U-8").expect("the sample has this work");
        done.outcome = "postponed".into();
        let shown = values(&view(&app, "crm-sync", &done));
        assert_eq!(shown[1], t("card.work_postponed"));
        assert_eq!(shown[3], t("card.detail_no_commit"));
    }

    #[test]
    fn a_full_run_shows_its_result_and_number_or_reuse() {
        let red = FullRun {
            green: false,
            run: Some(3),
        };
        assert_eq!(run_text(Some(red)), format!("{}, #3", t("card.detail_run_red")));
        let reused = FullRun { green: true, run: None };
        let expected = format!("{}, {}", t("card.detail_run_green"), t("card.detail_run_reused"));
        assert_eq!(run_text(Some(reused)), expected);
    }

    macro_rules! stub_areas {
        ($($area:path),*) => {$(impl $area for Stub {})*};
    }
    stub_areas!(
        crate::data::sessions::SessionsSource,
        crate::data::work::WorkSource,
        crate::data::notices::NoticeSource,
        crate::data::projects::ProjectsSource,
        crate::data::newproject::NewProjectSource,
        crate::data::devices::DeviceSource,
        crate::data::harness::HarnessSource,
        crate::data::systems::SystemsSource,
        crate::data::norms::NormsSource,
        crate::data::settings::SettingsSource
    );

    #[test]
    fn enter_opens_the_attempt_page_of_a_finished_work() {
        let mut app = sample_app();
        let work = Page::Work {
            project: "shop-bot".to_owned(),
            work: "U-11".to_owned(),
        };
        app.open(work);
        assert!(render_text(&mut app, 100, 20).contains(&t("card.hint_attempt")));
        press(&mut app, &[KeyCode::Enter]);
        let page = app.win().map(|w| w.page.clone());
        let (project, unit) = ("shop-bot".to_owned(), "U-11".to_owned());
        assert_eq!(page, Some(Page::Attempt { project, unit }));
    }

    #[test]
    fn the_stub_work_opens_its_attempt_page_too() {
        let mut app = App::new(Box::new(Stub));
        app.open(Page::Work {
            project: "p".to_owned(),
            work: "U-1".to_owned(),
        });
        press(&mut app, &[KeyCode::Enter]);
        let page = app.win().map(|w| w.page.clone());
        assert_eq!(
            page,
            Some(Page::Attempt {
                project: "p".to_owned(),
                unit: "U-1".to_owned()
            })
        );
    }

    #[test]
    fn the_journal_follows_the_merge_line() {
        let app = App::new(Box::new(Stub));
        let done = find(&app, "p", "U-1").expect("the stub has this work");
        let rows = view(&app, "p", &done).rows;
        let texts: Vec<_> = rows
            .iter()
            .filter_map(|r| r.cells.first())
            .map(|c| c.text.as_str())
            .collect();
        assert_eq!(values(&view(&app, "p", &done))[3], "c0ffee1");
        assert_eq!(values(&view(&app, "p", &done))[4], t("card.detail_not_run"));
        assert_eq!(texts[5], t("processes.unit_journal_head"));
        assert_eq!(texts[6], "09:00");
        assert_eq!(texts[7], t("processes.unit_journal_older"));
    }
}
