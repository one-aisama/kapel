//! The view model of a window page and the fitting of its table columns (R-122, R-129).

use super::rows::{Kind, Row, Table};
use super::widgets::width;

/// What a page draws in its window.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub tabs: Vec<String>,
    pub tab: usize,
    pub search: bool,
    /// Right side of the search row: a key and its word.
    pub filter: Option<(String, String)>,
    pub rows: Vec<Row>,
    pub panel: Vec<Row>,
    pub hints: Vec<(String, String)>,
    /// The small window; every other page takes the one large window, whatever its content.
    pub small: bool,
}

impl View {
    /// Number of selectable rows.
    pub fn selectable(&self) -> usize {
        self.rows.iter().filter(|r| r.kind == Kind::Item).count()
    }

    /// Positions the cursor can take; a page without selectable rows scrolls line by line.
    pub fn nav_count(&self) -> usize {
        match self.selectable() {
            0 => self.rows.len().max(1),
            n => n,
        }
    }
}

/// Window hints from pairs of a key and its text.
pub fn hints(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(key, text): &(&str, &str)| ((*key).to_owned(), (*text).to_owned());
    pairs.iter().map(owned).collect()
}

/// Tab names of a view.
pub fn tabs_of(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

/// Fits the columns to their content. Rows that share one table spec form a group: each fixed
/// column gets the width of its longest cell in the group (header included), capped by the
/// spec, and the state column the width of the longest state. So a group stays aligned.
pub fn fit(rows: &mut [Row]) {
    // Every width is taken before any row changes, so a fitted table cannot join another group.
    let mut done: Vec<(Table, Table)> = Vec::new();
    for row in rows.iter() {
        if !done.iter().any(|(spec, _)| *spec == row.table) {
            done.push((row.table.clone(), fitted(rows, &row.table)));
        }
    }
    for row in rows {
        if let Some((_, table)) = done.iter().find(|(spec, _)| *spec == row.table) {
            row.table = table.clone();
        }
    }
}

/// The widths of one group; a spec without fixed columns stays as it is.
fn fitted(rows: &[Row], spec: &Table) -> Table {
    if spec.lead.is_empty() && spec.mids.is_empty() {
        return spec.clone();
    }
    let longest = |at: usize| {
        rows.iter()
            .filter(|r| r.table == *spec && matches!(r.kind, Kind::Item | Kind::Info | Kind::Cols))
            .filter_map(|r| r.cells.get(at))
            .map(|cell| width(&cell.text))
            .max()
            .unwrap_or(0)
    };
    // An empty column keeps one cell; a cap of zero stays zero.
    let capped = |at: usize, cap: u16| longest(at).max(1).min(cap);
    let label = spec.lead.len();
    let lead = spec.lead.iter().enumerate();
    let mids = spec.mids.iter().enumerate();
    Table {
        lead: lead.map(|(k, &cap)| capped(k, cap)).collect(),
        mids: mids
            .map(|(k, &(cap, align))| (capped(label + 1 + k, cap), align))
            .collect(),
        state: longest(label + 1 + spec.mids.len()),
    }
}

/// Monochrome bar of `w` cells: filled blocks, then a dotted track.
pub fn bar(value: u32, max: u32, w: usize) -> String {
    let filled = u64::from(value) * w as u64 / u64::from(max.max(1));
    let filled = usize::try_from(filled).map_or(w, |f| f.min(w));
    format!("{}{}", "█".repeat(filled), "░".repeat(w - filled))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::{Align, c, cols, info, item};

    #[test]
    fn fit_aligns_the_header_and_the_rows_and_caps_a_long_cell() {
        let spec = Table::new(&[6], &[(8, Align::Right)], 20);
        let cells = |row: [&str; 4]| item(row.map(c).to_vec()).t(&spec);
        let mut rows = [
            cols(&spec, &["id", "name", "size", "state"]),
            cells(["a1", "first", "12", "waiting for it"]),
            cells(["a-very-long-id", "second", "7", "done"]),
        ];
        fit(&mut rows);
        let expected = Table::new(&[6], &[(4, Align::Right)], 14);
        assert!(rows.iter().all(|r| r.table == expected), "{rows:?}");
    }

    #[test]
    fn nav_count_without_selectable_rows_counts_every_row() {
        let mut view = View::default();
        assert_eq!(view.nav_count(), 1);
        view.rows = vec![info(vec![c("one")]), info(vec![c("two")])];
        assert_eq!((view.selectable(), view.nav_count()), (0, 2));
        view.rows.push(item(vec![c("three")]));
        assert_eq!((view.selectable(), view.nav_count()), (1, 1));
    }

    #[test]
    fn bar_fills_by_share_and_never_overflows() {
        assert_eq!(bar(0, 10, 4), "░░░░");
        assert_eq!(bar(5, 10, 4), "██░░");
        assert_eq!(bar(30, 10, 4), "████");
        assert_eq!(bar(0, 0, 2), "░░");
    }
}
