//! Types of the metrics page of the client link: each metric with its definition and figures (R-105, R-107).

use serde::{Deserialize, Serialize};

/// The value of one metric entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricFigure {
    /// A number carried in thousandths, so the types stay Eq.
    Number {
        milli: i64,
    },
    Share {
        part: u64,
        whole: u64,
    },
    NotChecked,
    NoData,
}

/// One keyed figure of a metric.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricEntry {
    pub key: String,
    pub figure: MetricFigure,
}

/// One metric of the page: its name, definition and figures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricLine {
    pub name: String,
    pub definition: String,
    pub entries: Vec<MetricEntry>,
}

#[cfg(test)]
mod tests {
    use super::{MetricEntry, MetricFigure, MetricLine};
    use crate::{Page, Query};

    #[test]
    fn the_metrics_page_and_query_round_trip_through_one_json_line() -> Result<(), serde_json::Error> {
        let figures = [
            MetricFigure::Number { milli: -1500 },
            MetricFigure::Share { part: 1, whole: 3 },
            MetricFigure::NotChecked,
            MetricFigure::NoData,
        ];
        let entry = |figure| MetricEntry {
            key: "k".to_string(),
            figure,
        };
        let page = Page::ProjectMetrics(vec![MetricLine {
            name: "n".to_string(),
            definition: "a\nb".to_string(),
            entries: figures.into_iter().map(entry).collect(),
        }]);
        let line = serde_json::to_string(&page)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        let query = Query::ProjectMetrics {
            project: "p".to_string(),
        };
        let line = serde_json::to_string(&query)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Query>(&line)?, query);
        Ok(())
    }
}
