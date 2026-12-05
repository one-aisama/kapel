//! The lines under a job opened in place: where its run stands and its tests (R-104, R-129).

use crate::app::App;
use crate::data::processes::Job;
use crate::data::processes::run::RunDetails;
use crate::draw::rows::{Row, c, info, kv};
use crate::pages::Win;
use crate::text::{fill, t};

/// The entry of an open job in the open set of a window.
fn key(job: &Job) -> String {
    format!("{}/{}", job.project, job.id)
}

/// Opens the job in place in the top window, or closes it.
pub(crate) fn toggle(app: &mut App, job: &Job) {
    let key = key(job);
    if let Some(top) = app.win_mut()
        && !top.open.remove(&key)
    {
        top.open.insert(key);
    }
}

/// The lines under the job: none while it is closed or the source has no details of its run.
pub(crate) fn under(app: &App, win: &Win, job: &Job) -> Vec<Row> {
    if !win.open.contains(&key(job)) {
        return Vec::new();
    }
    let details = app.source.run_details(&job.project, &job.id);
    details.map(|d| lines(&d)).unwrap_or_default()
}

/// Unit and attempt, device, state and outcome, then one line per test; none is selectable.
pub(crate) fn lines(run: &RunDetails) -> Vec<Row> {
    let unit = run.unit.as_ref().map(|u| fill("processes.run_unit", &[("unit", u)]));
    let attempt = run
        .attempt
        .map(|a| fill("processes.run_attempt", &[("attempt", &a.to_string())]));
    let place: Vec<String> = unit.into_iter().chain(attempt).collect();
    let mut rows = Vec::new();
    if !place.is_empty() {
        rows.push(info(vec![c(place.join(" · "))]));
    }
    if let Some(device) = &run.device {
        rows.push(kv(&t("processes.run_device"), device));
    }
    let outcome = run.outcome.as_ref();
    let state = outcome.map_or_else(|| run.state.clone(), |o| format!("{} · {o}", run.state));
    rows.push(kv(&t("processes.col_state"), state));
    let tests = run.tests.iter();
    rows.extend(tests.map(|test| kv(&test.name, test.state.label())));
    rows.into_iter().map(|row| row.pre("  ")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::processes::run::TestState;
    use crate::draw::rows::Kind;
    use crate::pages::processes::tests::drawn;
    use crate::shot::sample_app;

    #[test]
    fn a_run_is_shown_with_its_place_state_and_tests() {
        let details = sample_app().source.run_details("shop-bot", "209");
        let mut run = details.expect("the sample has this run");
        let rows = lines(&run);
        assert!(rows.iter().all(|r| r.kind == Kind::Info));
        let shown = drawn(&rows);
        let unit = fill("processes.run_unit", &[("unit", "U-12")]);
        let attempt = fill("processes.run_attempt", &[("attempt", "2")]);
        assert!(shown[0].ends_with(&format!("{unit} · {attempt}")), "{shown:?}");
        assert!(shown[1].ends_with(" console-linux"), "{shown:?}");
        assert!(shown[2].ends_with(" running"), "{shown:?}");
        assert!(shown[4].contains("a return restores the stock"), "{shown:?}");
        assert!(shown[4].ends_with(&TestState::Running.label()), "{shown:?}");
        assert_eq!(shown.len(), 6);
        (run.unit, run.attempt, run.device) = (None, None, None);
        run.outcome = Some("1 failed".to_owned());
        let shown = drawn(&lines(&run));
        assert!(shown[0].ends_with(" running · 1 failed"), "{shown:?}");
        assert_eq!(shown.len(), 4);
    }
}
