//! Code map freshness: merges and time since the latest code map build (R-105).

use crate::MetricValue;

/// How stale the code map is: merges finished after the latest build and the time since that build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Freshness {
    pub merges_since: u64,
    pub age_ms: u64,
}

/// Both values for the latest build; `None` when the map was never built. A merge at the build time is not counted.
pub fn freshness(codemap_built_ms: &[u64], merge_finished_ms: &[u64], now_ms: u64) -> Option<Freshness> {
    let built = codemap_built_ms.iter().copied().max()?;
    Some(Freshness {
        merges_since: merge_finished_ms.iter().filter(|&&m| m > built).count() as u64,
        age_ms: now_ms.saturating_sub(built),
    })
}

/// The metric `code_map_freshness`: merges since the latest build; `NotChecked` when the map was never built.
pub fn code_map_staleness(codemap_built_ms: &[u64], merge_finished_ms: &[u64], now_ms: u64) -> MetricValue {
    match freshness(codemap_built_ms, merge_finished_ms, now_ms) {
        Some(f) => MetricValue::Number(f.merges_since as f64),
        None => MetricValue::NotChecked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_after_the_build_are_counted() {
        let f = freshness(&[100], &[50, 150, 200], 300);
        assert_eq!(f.map(|f| f.merges_since), Some(2));
        assert_eq!(
            code_map_staleness(&[100], &[50, 150, 200], 300),
            MetricValue::Number(2.0)
        );
    }

    #[test]
    fn never_built_gives_none_and_not_checked() {
        assert_eq!(freshness(&[], &[10, 20], 300), None);
        assert_eq!(code_map_staleness(&[], &[10, 20], 300), MetricValue::NotChecked);
    }

    #[test]
    fn age_is_now_minus_the_latest_build() {
        assert_eq!(freshness(&[100, 250], &[], 300).map(|f| f.age_ms), Some(50));
        assert_eq!(freshness(&[400], &[], 300).map(|f| f.age_ms), Some(0));
    }

    #[test]
    fn unsorted_input_gives_the_same_result() {
        assert_eq!(
            freshness(&[250, 100], &[200, 50, 150, 300], 400),
            freshness(&[100, 250], &[50, 150, 200, 300], 400)
        );
        assert_eq!(
            freshness(&[250, 100], &[200, 50, 150, 300], 400).map(|f| f.merges_since),
            Some(1)
        );
    }

    #[test]
    fn a_merge_at_the_build_time_is_not_counted() {
        assert_eq!(freshness(&[100], &[100], 300).map(|f| f.merges_since), Some(0));
    }
}
