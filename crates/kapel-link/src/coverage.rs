//! Types of the coverage page of the client link: topic gaps and requirements no test names (R-148, R-149, R-120).

use serde::{Deserialize, Serialize};

/// A topic the requirements must cover where nothing is known yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageGap {
    pub topic: String,
    pub note: String,
}

/// The gaps of a project's requirements and the requirements no test names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoveragePage {
    pub gaps: Vec<CoverageGap>,
    pub untested: Vec<u32>,
    pub total: u32,
    pub share_percent: u32,
    /// False when no table exists: the setting is off or there is no test mark.
    pub traced: bool,
}

#[cfg(test)]
mod tests {
    use super::{CoverageGap, CoveragePage};
    use crate::{Page, Query};

    #[test]
    fn the_page_and_the_query_round_trip_and_an_unknown_field_is_refused() -> Result<(), serde_json::Error> {
        let page = Page::ProjectCoverage(CoveragePage {
            gaps: vec![CoverageGap {
                topic: "t".into(),
                note: "a\nb".into(),
            }],
            untested: vec![3],
            total: 3,
            share_percent: 33,
            traced: true,
        });
        let line = serde_json::to_string(&page)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        let query = Query::ProjectCoverage { project: "p".into() };
        let asked = serde_json::to_string(&query)?;
        assert!(!asked.contains('\n'), "{asked}");
        assert_eq!(serde_json::from_str::<Query>(&asked)?, query);
        let extra = line.replace(r#""total":3"#, r#""total":3,"other":1"#);
        assert!(serde_json::from_str::<Page>(&extra).is_err());
        let extra = line.replace(r#""topic":"t""#, r#""topic":"t","other":1"#);
        assert!(serde_json::from_str::<Page>(&extra).is_err());
        Ok(())
    }
}
