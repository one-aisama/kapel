//! The row model of the tables and lists of the windows, with the search over rows (R-122).

use crate::theme;
use ratatui::style::Style;

/// A piece of text with its style.
#[derive(Clone, Debug)]
pub struct Cell {
    pub text: String,
    pub style: Style,
}

/// Side of a column its text is set against.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Left,
    Right,
}

/// Column layout of a table section: fixed columns before the label (`lead`), fixed columns
/// between the label and the state (`mids`, anchored from the right), and the width reserved
/// for the state, which ends at the right edge of the window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub lead: Vec<u16>,
    pub mids: Vec<(u16, Align)>,
    pub state: u16,
}

impl Table {
    pub fn new(lead: &[u16], mids: &[(u16, Align)], state: u16) -> Table {
        Table {
            lead: lead.to_vec(),
            mids: mids.to_vec(),
            state,
        }
    }
}

/// What a row is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Selectable table row.
    Item,
    /// Table row that is not selectable.
    Info,
    /// Section header: dim text with a rule running to the right edge.
    Head,
    /// Column names of a table, dim.
    Cols,
    /// Free text from the label column on.
    Text,
    /// Answer keys under an item: bold key and dim word.
    Keys,
    Blank,
}

/// One line of a window.
#[derive(Clone, Debug)]
pub struct Row {
    pub kind: Kind,
    /// Tree prefix drawn faint before the label.
    pub pre: String,
    /// In a table row: lead cells, label, mid cells, state.
    pub cells: Vec<Cell>,
    pub table: Table,
}

impl Row {
    /// Puts the row into the columns of a table.
    pub fn t(mut self, table: &Table) -> Row {
        self.table = table.clone();
        self
    }

    /// Sets the tree prefix.
    pub fn pre(mut self, prefix: impl Into<String>) -> Row {
        self.pre = prefix.into();
        self
    }

    /// The last cell of a table row, its state or value; an empty cell is no state.
    pub fn state(&self) -> Option<&Cell> {
        if !matches!(self.kind, Kind::Item | Kind::Info | Kind::Cols) {
            return None;
        }
        let at = self.table.lead.len() + 1 + self.table.mids.len();
        self.cells.get(at).filter(|c| !c.text.is_empty())
    }
}

/// A cell without a style of its own.
pub fn c(text: impl Into<String>) -> Cell {
    cs(text, Style::new())
}

/// A styled cell.
pub fn cs(text: impl Into<String>, style: Style) -> Cell {
    Cell {
        text: text.into(),
        style,
    }
}

fn row(kind: Kind, cells: Vec<Cell>) -> Row {
    Row {
        kind,
        pre: String::new(),
        cells,
        table: Table::default(),
    }
}

pub fn item(cells: Vec<Cell>) -> Row {
    row(Kind::Item, cells)
}

pub fn info(cells: Vec<Cell>) -> Row {
    row(Kind::Info, cells)
}

pub fn head(text: impl Into<String>) -> Row {
    row(Kind::Head, vec![cs(text, theme::dim())])
}

pub fn cols(table: &Table, names: &[&str]) -> Row {
    let cells = names.iter().map(|n| cs(*n, theme::dim())).collect();
    row(Kind::Cols, cells).t(table)
}

pub fn text(text: impl Into<String>) -> Row {
    row(Kind::Text, vec![cs(text, theme::dim())])
}

pub fn text_cells(cells: Vec<Cell>) -> Row {
    row(Kind::Text, cells)
}

/// Pairs of a key and its word.
pub fn keys(pairs: &[(String, String)]) -> Row {
    let cells = pairs.iter().flat_map(|(k, w)| [c(k), c(w)]).collect();
    row(Kind::Keys, cells)
}

pub fn blank() -> Row {
    row(Kind::Blank, Vec::new())
}

/// Label on the left, bright value at the right edge.
pub fn kv(label: &str, value: impl Into<String>) -> Row {
    kv_styled(label, value, theme::bright())
}

/// Label on the left, value in its own style at the right edge.
pub fn kv_styled(label: &str, value: impl Into<String>, style: Style) -> Row {
    info(vec![c(label), cs(value, style)])
}

/// The text of a row that the search looks through: the prefix and the cells.
pub fn row_text(row: &Row) -> String {
    let cells: Vec<&str> = row.cells.iter().map(|c| c.text.as_str()).collect();
    format!("{}{}", row.pre, cells.join(" "))
}

/// Whether the text contains the query, ignoring case; an empty query matches every text.
pub fn matches(query: &str, text: &str) -> bool {
    text.to_lowercase().contains(&query.to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_is_the_last_cell_of_table_rows_only() {
        let table = Table::new(&[4], &[(6, Align::Right)], 8);
        let cells = || ["id", "name", "12", "active"].map(c).to_vec();
        let state = |r: Row| r.t(&table).state().map(|c| c.text.clone());
        for r in [item(cells()), info(cells())] {
            assert_eq!(state(r).as_deref(), Some("active"));
        }
        let names = cols(&table, &["id", "name", "size", "state"]);
        assert_eq!(state(names).as_deref(), Some("state"));
        assert_eq!(kv("name", "value").state().map(|c| &*c.text), Some("value"));
        assert_eq!(state(text_cells(cells())), None);
        // A row without its last cell, or with an empty one, has no state.
        assert_eq!(state(item(["id", "name", "12"].map(c).to_vec())), None);
        assert_eq!(state(item(["id", "name", "12", ""].map(c).to_vec())), None);
    }

    #[test]
    fn row_text_includes_the_prefix() {
        let r = item(vec![c("session"), c("active")]).pre("└ ");
        assert_eq!(row_text(&r), "└ session active");
        assert_eq!(row_text(&blank()), "");
    }

    #[test]
    fn matches_ignores_case() {
        assert!(matches("DESK-linux", "└ Desk-Linux active"));
        assert!(matches("", "anything"));
        assert!(!matches("laptop", "desk-linux"));
    }
}
