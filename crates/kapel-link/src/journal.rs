//! Types of the journal page of the client link: the events of a project or unit, without event data (R-098).

use serde::{Deserialize, Serialize};

/// One journal event as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalLine {
    pub seq: u64,
    pub at_ms: u64,
    pub kind: String,
    pub project: String,
    pub unit: Option<String>,
    pub attempt: Option<u32>,
    pub run: Option<String>,
    pub device: Option<String>,
    pub role: String,
    pub session: Option<String>,
    pub harness: Option<String>,
    pub model: Option<String>,
    pub outcome: Option<String>,
    pub commit: Option<String>,
    pub package_version: Option<String>,
    pub cause: Option<u64>,
    /// The check of a `check_triggered` event.
    #[serde(default)]
    pub check: Option<String>,
    /// The no-result steps of a `gate_result` event, one `step: reason` each.
    #[serde(default)]
    pub no_result_steps: Vec<String>,
}

/// One project note as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteLine {
    pub at_ms: u64,
    pub unit: Option<String>,
    pub file: String,
    pub what: String,
}

/// A part of the journal; `older` says that earlier events exist. `notes` are the newest project notes of the
/// whole journal and `note_count` their total; a page of one unit has none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalPage {
    pub lines: Vec<JournalLine>,
    pub older: bool,
    pub notes: Vec<NoteLine>,
    pub note_count: u64,
}

#[cfg(test)]
mod tests {
    use super::{JournalLine, JournalPage, NoteLine};
    use crate::Page;

    #[test]
    fn the_journal_page_round_trips_through_one_json_line() -> Result<(), serde_json::Error> {
        let text = || Some("a\nb".to_string());
        let full = JournalLine {
            seq: 2,
            at_ms: 3,
            kind: "k".to_string(),
            project: "p".to_string(),
            unit: text(),
            attempt: Some(1),
            run: text(),
            device: text(),
            role: "r".to_string(),
            session: text(),
            harness: text(),
            model: text(),
            outcome: text(),
            commit: text(),
            package_version: text(),
            cause: Some(1),
            check: text(),
            no_result_steps: vec!["mutants: x".to_string()],
        };
        let bare = JournalLine {
            unit: None,
            attempt: None,
            run: None,
            device: None,
            session: None,
            harness: None,
            model: None,
            outcome: None,
            commit: None,
            package_version: None,
            cause: None,
            check: None,
            no_result_steps: Vec::new(),
            ..full.clone()
        };
        let page = Page::Journal(JournalPage {
            lines: vec![full, bare],
            older: true,
            notes: vec![NoteLine {
                at_ms: 4,
                unit: text(),
                file: "f".to_string(),
                what: "a\nb".to_string(),
            }],
            note_count: 1,
        });
        let line = serde_json::to_string(&page)?;
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Page>(&line)?, page);
        Ok(())
    }
}
