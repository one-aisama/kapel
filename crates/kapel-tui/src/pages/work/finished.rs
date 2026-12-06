//! The page of a finished work: title, state, finish date, merge commit, attempt and journal (R-127).

use super::{attempt, journal};
use crate::app::App;
use crate::data::card::DoneWork;
use crate::draw::rows::kv;
use crate::draw::view::{View, hints};
use crate::text::t;

/// The finished work with this unit in the journal of the project.
pub(super) fn find(app: &App, project: &str, work: &str) -> Option<DoneWork> {
    let structure = app.source.structure(project);
    structure.done.into_iter().find(|d| d.unit == work)
}

/// The page of the finished work: only going back is offered.
pub(super) fn view(app: &App, project: &str, done: &DoneWork) -> View {
    let merged = app.source.merge_state(project).map(|m| m.merged);
    let found = merged.into_iter().flatten().find(|m| m.unit == done.unit);
    let commit = found
        .and_then(|m| m.commit)
        .unwrap_or_else(|| t("card.detail_no_commit"));
    let mut rows = vec![
        kv(&t("card.detail_title"), &done.name),
        kv(&t("card.detail_state"), t("card.work_done")),
        kv(&t("card.detail_finished"), &done.date),
        kv(&t("card.detail_merge"), commit),
    ];
    let current = app.source.attempt(project, &done.unit);
    rows.extend(current.iter().flat_map(attempt::lines));
    let events = app.source.unit_journal(project, &done.unit);
    rows.extend(events.iter().flat_map(journal::lines));
    View {
        rows,
        hints: hints(&[("Esc", &t("card.hint_back"))]),
        ..View::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::sample_app;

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
        assert!(find(&app, "shop-bot", "deals-report").is_none());
    }

    #[test]
    fn without_a_merge_state_the_commit_is_a_dash() {
        let app = sample_app();
        let done = find(&app, "crm-sync", "U-8").expect("the sample has this work");
        let shown = view(&app, "crm-sync", &done);
        assert_eq!(values(&shown)[3], t("card.detail_no_commit"));
        assert_eq!(shown.hints.len(), 1);
    }
}
