//! The metrics page of a project: the twenty-four metrics computed from its journal events (R-105, R-153).

use kapel_core::pages::Refusal;
use kapel_journal::{KAPEL_WIDE, Recorded};
use kapel_link::{MetricEntry, MetricFigure, MetricLine};
use kapel_metrics::{MetricId, MetricValue, Settings, Window};
use kapel_reqs::trace::Table;
use kapel_wire::metricsreport::report;
use kapel_wire::settingslog::settings_from_events;

const SHORT_RUN: &str = "short_run_seconds";

fn figure(value: MetricValue) -> MetricFigure {
    match value {
        MetricValue::Number(n) => MetricFigure::Number {
            milli: (n * 1000.0).round() as i64,
        },
        MetricValue::Share { part, whole } => MetricFigure::Share { part, whole },
        MetricValue::NotChecked => MetricFigure::NotChecked,
        MetricValue::NoData => MetricFigure::NoData,
    }
}

/// One line per metric, from the events of the project and the Kapel-wide ones over the whole journal.
pub fn lines(
    events: &[Recorded],
    project: &str,
    now_ms: u64,
    all_rules: &[String],
) -> Result<Vec<MetricLine>, Refusal> {
    let own: Vec<Recorded> = events
        .iter()
        .filter(|r| r.event().project == project || r.event().project == KAPEL_WIDE)
        .cloned()
        .collect();
    let settings = settings_from_events(&own, project).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let short = settings.get(SHORT_RUN).or_else(|| Settings::default_of(SHORT_RUN));
    let window = Window {
        from_ms: 0,
        to_ms: u64::MAX,
    };
    let rows = report(&own, project, now_ms, short.unwrap_or_default(), window, all_rules);
    Ok(rows
        .into_iter()
        .map(|row| MetricLine {
            name: row.id.name().to_string(),
            definition: row.id.definition().to_string(),
            entries: row
                .values
                .into_iter()
                .map(|(key, value)| MetricEntry {
                    key,
                    figure: figure(value),
                })
                .collect(),
        })
        .collect())
}

/// Puts the untested requirements of the table of the main branch into their metric (R-149, R-153).
pub fn fill_untested(lines: &mut [MetricLine], table: &Table) {
    let (part, whole) = table.share();
    let name = MetricId::UntestedRequirementShare.name();
    let entries = lines.iter_mut().filter(|l| l.name == name).flat_map(|l| &mut l.entries);
    for entry in entries {
        entry.figure = MetricFigure::Share {
            part: part as u64,
            whole: whole as u64,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tests_out_of_gate_shows_its_definition_and_no_data_for_an_empty_journal() -> Result<(), String> {
        let lines = lines(&[], "p", 0, &[]).map_err(|e| format!("{e:?}"))?;
        let id = MetricId::TestsOutOfGate;
        let line = lines.iter().find(|l| l.name == id.name()).ok_or("no line")?;
        assert_eq!(line.definition, id.definition());
        let figures: Vec<_> = line.entries.iter().map(|e| &e.figure).collect();
        assert_eq!(figures, [&MetricFigure::NoData]);
        Ok(())
    }
}
