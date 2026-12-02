//! The Structure tab of the project card: the tree of parts and works with their states (R-127).

use crate::app::App;
use crate::data::card::{PartState, Section, WorkState};
use crate::draw::rows::{Cell, Row, Table, c, cs, item, text};
use crate::draw::view::View;
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

/// Width reserved for the state at the right edge.
const STATE: u16 = 12;

fn work_cell(state: WorkState) -> Cell {
    let (key, style) = match state {
        WorkState::Active => ("card.work_active", theme::bright()),
        WorkState::Waiting => ("card.work_waiting", theme::text()),
        WorkState::Removed => ("card.work_removed", theme::dim()),
        WorkState::Postponed => ("card.work_postponed", theme::dim()),
        WorkState::New => ("card.work_new", theme::bright()),
    };
    cs(t(key), style)
}

/// The state of a section, derived from its works, in the words of a work.
fn part_cell(state: PartState) -> Cell {
    match state {
        PartState::Active => work_cell(WorkState::Active),
        PartState::Waiting => work_cell(WorkState::Waiting),
        PartState::Empty => cs(t("card.part_empty"), theme::dim()),
    }
}

/// One line of the tree: a name with its state at the right edge.
fn line_of(name: Cell, state: Cell) -> Row {
    item(vec![name, state]).t(&Table::new(&[], &[], STATE))
}

/// The branch of a child and what continues below it.
fn fork(last: bool) -> (&'static str, &'static str) {
    if last { ("└─ ", "   ") } else { ("├─ ", "│  ") }
}

/// Adds what the section holds: its sub-sections, then its own works.
fn walk(section: &Section, indent: &str, rows: &mut Vec<Row>) {
    let mut left = section.sections.len() + section.works.len();
    for sub in &section.sections {
        left -= 1;
        let (branch, below) = fork(left == 0);
        let row = line_of(c(&sub.title), part_cell(sub.state()));
        rows.push(row.pre(format!("{indent}{branch}")));
        walk(sub, &format!("{indent}{below}"), rows);
    }
    for work in &section.works {
        left -= 1;
        let (branch, _) = fork(left == 0);
        let row = line_of(c(&work.title), work_cell(work.state));
        rows.push(row.pre(format!("{indent}{branch}")));
    }
}

/// The tree of the parts, or the text of a project without a structure.
fn tree_rows(parts: &[Section]) -> Vec<Row> {
    let mut rows = Vec::new();
    for part in parts {
        let title = cs(&part.title, theme::bright());
        rows.push(line_of(title, part_cell(part.state())));
        walk(part, "", &mut rows);
    }
    if rows.is_empty() {
        rows.push(text(t("card.no_structure")));
    }
    rows
}

/// The tab.
pub struct Structure;

impl PageImpl for Structure {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        View {
            rows: tree_rows(&app.source.structure(name).parts),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::Work;
    use crate::shot::sample_app;

    fn section(title: &str, sections: Vec<Section>, works: &[(&str, WorkState)]) -> Section {
        let work = |&(name, state): &(&str, WorkState)| Work {
            id: name.to_owned(),
            title: name.to_owned(),
            state,
            note: None,
        };
        Section {
            title: title.to_owned(),
            sections,
            works: works.iter().map(work).collect(),
        }
    }

    #[test]
    fn sub_parts_come_before_works_with_tree_prefixes() {
        let first = section("first", vec![], &[("a", WorkState::Active)]);
        let second = section("second", vec![], &[("b", WorkState::Waiting)]);
        let part = section("part", vec![first, second], &[]);
        let mixed = section(
            "mixed",
            vec![section("sub", vec![], &[])],
            &[("c", WorkState::New), ("d", WorkState::Removed)],
        );
        let rows = tree_rows(&[part, mixed]);
        let names: Vec<_> = rows.iter().map(|r| format!("{}{}", r.pre, r.cells[0].text)).collect();
        assert_eq!(
            names,
            [
                "part",
                "├─ first",
                "│  └─ a",
                "└─ second",
                "   └─ b",
                "mixed",
                "├─ sub",
                "├─ c",
                "└─ d",
            ]
        );
    }

    #[test]
    fn sections_derive_their_state_and_works_show_their_own() {
        let busy = section("busy", vec![], &[("a", WorkState::Active)]);
        let top = section("top", vec![busy], &[("b", WorkState::Waiting)]);
        let new = section("new", vec![], &[("c", WorkState::New)]);
        let idle = section(
            "idle",
            vec![],
            &[("d", WorkState::Removed), ("e", WorkState::Postponed)],
        );
        let rows = tree_rows(&[top, new, idle]);
        let states: Vec<_> = rows.iter().filter_map(Row::state).map(|c| c.text.clone()).collect();
        let keys = [
            "card.work_active",
            "card.work_active",
            "card.work_active",
            "card.work_waiting",
            "card.work_waiting",
            "card.work_new",
            "card.part_empty",
            "card.work_removed",
            "card.work_postponed",
        ];
        assert_eq!(states, keys.map(t));
    }

    #[test]
    fn the_tab_shows_the_project_tree_or_says_there_is_none() {
        let mut app = sample_app();
        app.project_page("crm-sync", 2);
        let view = app.win().map(|w| Structure.view(&app, w)).unwrap_or_default();
        assert_eq!(view.rows[0].cells[0].text, "Contacts");
        assert_eq!(tree_rows(&[])[0].cells[0].text, t("card.no_structure"));
    }
}
