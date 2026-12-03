//! The `DECISION: wave` answer of a wave review, parsed and checked (R-043).

use crate::wavereview::Review;
use kapel_plan::ItemOutcome;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    items: Vec<WaveEntry>,
}

/// What the center answered about one open item of the wave.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WaveEntry {
    pub item: String,
    pub outcome: ItemOutcome,
    #[serde(default)]
    pub reason: String,
    /// Why the item does not move; never blank for a stalled item.
    pub analysis: Option<String>,
    /// The new wording of an overridden item.
    pub title: Option<String>,
}

/// Reads the line `DECISION: wave` and one JSON object: each open item of the review has exactly one outcome, no
/// other item is named, and each item of `stalled` has an analysis.
pub fn parse(review: &Review, stalled: &[String], text: &str) -> Result<Vec<WaveEntry>, String> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    // serde also reads a struct from an array, so the object form is checked here.
    if first.trim_end() != "DECISION: wave" || !rest.trim_start().starts_with('{') {
        return Err("the answer must be the line `DECISION: wave` and then one JSON object".to_string());
    }
    let answer: Answer = serde_json::from_str(rest).map_err(|e| format!("bad decision JSON: {e}"))?;
    if let Some(other) = answer.items.iter().find(|e| !review.items.contains(&e.item)) {
        return Err(format!("item {} is not open in this wave", other.item));
    }
    for id in &review.items {
        let count = answer.items.iter().filter(|e| e.item == *id).count();
        if count != 1 {
            return Err(format!("item {id} needs exactly one outcome, got {count}"));
        }
    }
    let unexplained = answer
        .items
        .iter()
        .find(|e| stalled.contains(&e.item) && e.analysis.as_deref().is_none_or(|a| a.trim().is_empty()));
    if let Some(entry) = unexplained {
        return Err(format!("stalled item {} needs an analysis", entry.item));
    }
    Ok(answer.items)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = r#"{"item":"P-1","outcome":"cut_finer","reason":"why","analysis":"blocked"}"#;
    const SECOND: &str = r#"{"item":"P-2","outcome":"continue"}"#;

    fn parsed(items: &[&str]) -> Result<Vec<WaveEntry>, String> {
        let review = Review {
            wave: 1,
            seq: 7,
            items: vec!["P-1".to_string(), "P-2".to_string()],
        };
        let text = format!("DECISION: wave\n{{\"items\":[{}]}}", items.join(","));
        parse(&review, &["P-1".to_string()], &text)
    }

    #[test]
    fn a_good_answer_is_read() {
        let first = WaveEntry {
            item: "P-1".to_string(),
            outcome: ItemOutcome::CutFiner,
            reason: "why".to_string(),
            analysis: Some("blocked".to_string()),
            title: None,
        };
        let second = WaveEntry {
            item: "P-2".to_string(),
            outcome: ItemOutcome::Continue,
            reason: String::new(),
            analysis: None,
            title: None,
        };
        assert_eq!(parsed(&[FIRST, SECOND]), Ok(vec![first, second]));
    }

    #[test]
    fn a_missing_item_another_item_and_a_missing_analysis_are_refused() {
        let other = SECOND.replace("P-2", "P-9");
        let blank = FIRST.replace("blocked", " ");
        let absent = FIRST.replace(r#","analysis":"blocked""#, "");
        let cases: [(&[&str], &str); 4] = [
            (&[FIRST], "item P-2 needs exactly one outcome, got 0"),
            (&[FIRST, SECOND, &other], "item P-9 is not open"),
            (&[&blank, SECOND], "stalled item P-1 needs an analysis"),
            (&[&absent, SECOND], "stalled item P-1 needs an analysis"),
        ];
        for (items, why) in cases {
            let got = parsed(items);
            assert!(matches!(&got, Err(e) if e.contains(why)), "{items:?}: {got:?}");
        }
    }
}
