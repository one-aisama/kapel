//! The lines under the fields of a work: its current attempt with steps, runs and tests (R-104, R-127).

use crate::data::processes::attempt::{AttemptDetails, AttemptRun, Step, StepState};
use crate::draw::rows::{Row, blank, cs, head, info, kv};
use crate::text::{fill, t};
use crate::theme;
use ratatui::style::Style;

/// The heading, then one line per step, run and test; none is selectable.
pub(super) fn lines(attempt: &AttemptDetails) -> Vec<Row> {
    let number = attempt.attempt.map_or_else(
        || t("processes.attempt_head"),
        |n| fill("processes.attempt_head_number", &[("attempt", &n.to_string())]),
    );
    let title: Vec<String> = [number].into_iter().chain(attempt.status.clone()).collect();
    let mut rows = vec![blank(), head(title.join(" · "))];
    rows.extend(attempt.steps.iter().map(step));
    rows.extend(attempt.runs.iter().map(run));
    if !attempt.tests.is_empty() {
        rows.push(head(t("processes.attempt_tests")));
        let tests = attempt.tests.iter();
        rows.extend(tests.map(|test| kv(&test.name, test.state.label())));
    }
    rows
}

/// A step with its state at the right edge; the current one is bright.
fn step(step: &Step) -> Row {
    let (name, state) = if step.state == StepState::Current {
        (theme::bright(), theme::bright())
    } else {
        (Style::new(), theme::dim())
    };
    info(vec![cs(&step.name, name), cs(step.state.label(), state)])
}

/// A run with its state and, once it has one, its outcome.
fn run(run: &AttemptRun) -> Row {
    let outcome = run.outcome.as_ref();
    let state = outcome.map_or_else(|| run.state.clone(), |o| format!("{} · {o}", run.state));
    kv(&fill("processes.attempt_run", &[("run", &run.id)]), state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::Kind;
    use crate::pages::processes::tests::drawn;
    use crate::shot::sample_app;

    #[test]
    fn an_attempt_is_shown_with_its_heading_steps_runs_and_tests() {
        let found = sample_app().source.attempt("crm-sync", "deals-report");
        let mut attempt = found.expect("the sample has this attempt");
        let rows = lines(&attempt);
        assert!(
            rows.iter()
                .all(|r| matches!(r.kind, Kind::Info | Kind::Head | Kind::Blank))
        );
        let number = fill("processes.attempt_head_number", &[("attempt", "2")]);
        assert_eq!(rows[1].cells[0].text, format!("{number} · waiting"));
        let bright: Vec<_> = rows[2..5].iter().map(|r| r.cells[0].style == theme::bright()).collect();
        assert_eq!(bright, [false, true, false]);
        let shown = drawn(&rows);
        assert!(shown[1].ends_with(&StepState::Current.label()), "{shown:?}");
        assert!(shown[3].ends_with(" finished · failed"), "{shown:?}");
        assert!(shown[4].ends_with(" queued"), "{shown:?}");
        assert!(shown[6].ends_with(&attempt.tests[1].state.label()), "{shown:?}");
        assert_eq!(shown.len(), 7);
        (attempt.attempt, attempt.status) = (None, None);
        attempt.tests.clear();
        let rows = lines(&attempt);
        assert_eq!(rows[1].cells[0].text, t("processes.attempt_head"));
        assert_eq!(rows.len(), 7);
    }
}
