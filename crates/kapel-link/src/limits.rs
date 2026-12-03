//! Types of the numeric settings of a project in the client link: each value with its change history (R-106).

use serde::{Deserialize, Serialize};

/// One change of a numeric setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitChange {
    pub was: u64,
    pub became: u64,
    pub who: String,
    pub why: String,
    pub at_ms: u64,
}

/// One numeric setting of a project as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitRow {
    pub name: String,
    pub value: u64,
    pub history: Vec<LimitChange>,
}

#[cfg(test)]
mod tests {
    use super::{LimitChange, LimitRow};
    use crate::Page;

    #[test]
    fn the_limits_page_round_trips_through_one_json_line() -> Result<(), serde_json::Error> {
        let change = LimitChange {
            was: 1,
            became: 2,
            who: "w".to_string(),
            why: "a\nb".to_string(),
            at_ms: 3,
        };
        let page = Page::ProjectLimits(vec![LimitRow {
            name: "n".to_string(),
            value: 2,
            history: vec![change],
        }]);
        let line = serde_json::to_string(&page)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        Ok(())
    }
}
