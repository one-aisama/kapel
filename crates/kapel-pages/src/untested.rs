//! The requirements of the baseline that no test names, with their share (R-149).

use kapel_reqs::trace::Table;

/// Data of the page: untested requirement numbers and their share of all checked by a test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UntestedPage {
    pub untested: Vec<u32>,
    pub total: usize,
    pub share_percent: u32,
}

/// Build the page from the requirement to test table; the share is rounded down.
pub fn page(table: &Table) -> UntestedPage {
    let (missing, total) = table.share();
    let share_percent = (missing * 100)
        .checked_div(total)
        .map_or(0, |share| u32::try_from(share).unwrap_or(100));
    UntestedPage {
        untested: table.untested.clone(),
        total,
        share_percent,
    }
}

#[cfg(test)]
mod tests {
    use super::page;
    use kapel_reqs::trace::Table;

    #[test]
    fn one_of_three_untested() {
        let table = Table {
            rows: vec![(1, vec!["a.rs".to_owned()]), (2, vec!["b.rs".to_owned()])],
            untested: vec![3],
        };
        let shown = page(&table);
        assert_eq!(shown.untested, vec![3]);
        assert_eq!(shown.total, 3);
        assert_eq!(shown.share_percent, 33);
    }

    #[test]
    fn empty_table_gives_zero() {
        let table = Table {
            rows: Vec::new(),
            untested: Vec::new(),
        };
        assert_eq!(page(&table).share_percent, 0);
    }
}
