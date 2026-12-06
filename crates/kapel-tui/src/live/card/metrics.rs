//! The mapping of the metrics page of the link to the project card (R-105, R-107).

use kapel_link::{MetricEntry, MetricFigure, MetricLine};

use crate::data::card::{Metric, MetricValue};

/// Thousandths shown with one decimal, rounded half away from zero.
fn number(milli: i64) -> String {
    let tenths = milli.unsigned_abs().saturating_add(50) / 100;
    let sign = if milli < 0 && tenths > 0 { "-" } else { "" };
    format!("{sign}{}.{}", tenths / 10, tenths % 10)
}

fn entry(entry: MetricEntry) -> (String, MetricValue) {
    let value = match entry.figure {
        MetricFigure::Number { milli } => MetricValue::Number(number(milli)),
        MetricFigure::Share { part, whole } => MetricValue::Share { part, whole },
        MetricFigure::NotChecked => MetricValue::NotChecked,
        MetricFigure::NoData => MetricValue::NoData,
    };
    (entry.key, value)
}

pub(super) fn metric(line: MetricLine) -> Metric {
    Metric {
        name: line.name,
        definition: line.definition,
        entries: line.entries.into_iter().map(entry).collect(),
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError, Page};

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    fn entry(key: &str, figure: MetricFigure) -> MetricEntry {
        MetricEntry {
            key: key.to_owned(),
            figure,
        }
    }

    #[test]
    fn each_figure_kind_maps_and_numbers_get_one_decimal() {
        let entries = vec![
            entry("a", MetricFigure::Number { milli: 2000 }),
            entry("b", MetricFigure::Number { milli: -1550 }),
            entry("c", MetricFigure::Share { part: 1, whole: 3 }),
            entry("d", MetricFigure::NotChecked),
            entry("e", MetricFigure::NoData),
        ];
        let line = MetricLine {
            name: "n".to_owned(),
            definition: "d".to_owned(),
            entries,
        };
        let page = Page::ProjectMetrics(vec![line]);
        let shown = live(Ok(page), Ok(Done { seq: None })).0.metrics("p");
        let values: Vec<_> = shown.iter().flatten().flat_map(|m| m.entries.clone()).collect();
        let expected = [
            ("a", MetricValue::Number("2.0".to_owned())),
            ("b", MetricValue::Number("-1.6".to_owned())),
            ("c", MetricValue::Share { part: 1, whole: 3 }),
            ("d", MetricValue::NotChecked),
            ("e", MetricValue::NoData),
        ];
        let expected: Vec<_> = expected.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        assert_eq!(values, expected);
        assert_eq!(
            shown.map(|m| (m[0].name.clone(), m[0].definition.clone())),
            Some(("n".into(), "d".into()))
        );
    }

    #[test]
    fn a_failed_link_gives_no_metrics() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert_eq!(failed.metrics("p"), None);
    }
}
