//! The Structure tab of the project card: the tree of parts and works, then the journal of finished works (R-127).

use crate::app::{App, Edit, EditKind};
use crate::data::card::{DoneWork, PartState, Section, WorkState};
use crate::draw::rows::{Cell, Row, Table, blank, c, cs, head, item, text};
use crate::draw::view::View;
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

/// Width reserved for the state at the right edge.
const STATE: u16 = 20;

fn work_cell(state: WorkState) -> Cell {
    let (key, style) = match state {
        WorkState::Active => ("card.work_active", theme::bright()),
        WorkState::Waiting => ("card.work_waiting", theme::text()),
        WorkState::Stuck => ("card.work_stuck", theme::text()),
        WorkState::WaitsAnswer => ("card.work_waits_answer", theme::text()),
        WorkState::WaitsRun => ("card.work_waits_run", theme::text()),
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

/// The title of a part, with a badge when it carries the owner's view (R-045).
fn title_of(part: &Section) -> String {
    if part.view {
        format!("{} [{}]", part.title, t("card.part_view"))
    } else {
        part.title.clone()
    }
}

/// The branch of a child and what continues below it.
fn fork(last: bool) -> (&'static str, &'static str) {
    if last { ("└─ ", "   ") } else { ("├─ ", "│  ") }
}

/// A selectable line of the tree with the id of its work; a section has none.
type Entry = (Row, Option<String>);

/// Adds what the section holds: its sub-sections, then its own works.
fn walk(section: &Section, indent: &str, lines: &mut Vec<Entry>) {
    let mut left = section.sections.len() + section.works.len();
    for sub in &section.sections {
        left -= 1;
        let (branch, below) = fork(left == 0);
        let row = line_of(c(title_of(sub)), part_cell(sub.state()));
        lines.push((row.pre(format!("{indent}{branch}")), None));
        walk(sub, &format!("{indent}{below}"), lines);
    }
    for work in &section.works {
        left -= 1;
        let (branch, _) = fork(left == 0);
        let row = line_of(c(&work.title), work_cell(work.state));
        lines.push((row.pre(format!("{indent}{branch}")), Some(work.id.clone())));
    }
}

/// The lines of the tree from top to bottom.
fn entries(parts: &[Section]) -> Vec<Entry> {
    let mut lines = Vec::new();
    for part in parts {
        let title = cs(title_of(part), theme::bright());
        lines.push((line_of(title, part_cell(part.state())), None));
        walk(part, "", &mut lines);
    }
    lines
}

/// The tree of the parts, or the text of a project without a structure.
fn tree_rows(parts: &[Section]) -> Vec<Row> {
    let mut rows: Vec<Row> = entries(parts).into_iter().map(|(row, _)| row).collect();
    if rows.is_empty() {
        rows.push(text(t("card.no_structure")));
    }
    rows
}

/// The label of the outcome of a finished work: merged and done read "done".
pub fn outcome_label(outcome: &str) -> String {
    match outcome {
        "removed" => t("card.work_removed"),
        "postponed" => t("card.work_postponed"),
        _ => t("card.work_done"),
    }
}

/// The journal: the date and the name of every finished work.
fn journal_rows(done: &[DoneWork]) -> Vec<Row> {
    let table = Table::new(&[5], &[], STATE);
    let mut rows = vec![blank(), head(t("card.head_done"))];
    rows.extend(done.iter().map(
        |DoneWork {
             date, name, outcome, ..
         }| {
            let state = cs(outcome_label(outcome), theme::dim());
            item(vec![c(date), c(name), state]).t(&table)
        },
    ));
    if done.is_empty() {
        rows.push(text(t("card.no_done")));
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
        let structure = app.source.structure(name);
        let mut rows = tree_rows(&structure.parts);
        rows.extend(journal_rows(&structure.done));
        View {
            rows,
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Page::Project(name) = &win.page else {
            return;
        };
        let structure = app.source.structure(name);
        let lines = entries(&structure.parts);
        let work = match lines.get(win.sel) {
            Some((_, Some(work))) => work.clone(),
            Some((_, None)) => return app.say(t("card.section_state")),
            None => match structure.done.get(win.sel - lines.len()) {
                Some(done) => done.unit.clone(),
                None => return,
            },
        };
        app.open(Page::Work {
            project: name.clone(),
            work,
        });
    }

    fn action(&self, app: &mut App, _win: &Win, key: char) {
        if key == 'v' {
            // The tab has one text entry, so the kind only has to exist.
            app.edit = Some(Edit {
                kind: EditKind::Override,
                label: "card.view_entry".to_owned(),
                text: String::new(),
            });
        }
    }

    fn commit_edit(&self, app: &mut App, win: &Win, _kind: EditKind, text: &str) {
        let Page::Project(name) = &win.page else {
            return;
        };
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        match app.source.change_view(name, text) {
            Ok(()) => app.say(t("card.view_sent")),
            Err(_) => app.say(t("card.view_refused")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::Work;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    fn section(title: &str, sections: Vec<Section>, works: &[(&str, WorkState)]) -> Section {
        let work = |&(name, state): &(&str, WorkState)| Work {
            id: name.to_owned(),
            title: name.to_owned(),
            state,
            note: None,
            wait: None,
        };
        Section {
            title: title.to_owned(),
            view: false,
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
    fn stuck_and_held_works_show_labels_that_fit_the_column() {
        let works = [
            ("a", WorkState::Stuck),
            ("b", WorkState::WaitsAnswer),
            ("c", WorkState::WaitsRun),
        ];
        let rows = tree_rows(&[section("held", vec![], &works)]);
        let states: Vec<_> = rows.iter().filter_map(Row::state).map(|c| c.text.clone()).collect();
        let keys = [
            "card.work_waiting",
            "card.work_stuck",
            "card.work_waits_answer",
            "card.work_waits_run",
        ];
        assert_eq!(states, keys.map(t));
        assert!(states.iter().all(|s| s.chars().count() < usize::from(STATE)));
    }

    #[test]
    fn only_parts_with_the_owner_view_carry_the_badge() {
        let seen = |title| Section {
            view: true,
            ..section(title, vec![], &[])
        };
        let plain = section("plain", vec![seen("sub")], &[("a", WorkState::New)]);
        let rows = tree_rows(&[plain, seen("top")]);
        let names: Vec<_> = rows.iter().map(|r| r.cells[0].text.clone()).collect();
        let badge = t("card.part_view");
        let (sub, top) = (format!("sub [{badge}]"), format!("top [{badge}]"));
        assert_eq!(names, ["plain", sub.as_str(), "a", top.as_str()]);
    }

    #[test]
    fn the_tab_shows_the_project_tree_or_says_there_is_none() {
        let mut app = sample_app();
        app.project_page("crm-sync", 2);
        let view = app.win().map(|w| Structure.view(&app, w)).unwrap_or_default();
        assert_eq!(view.rows[0].cells[0].text, "Contacts");
        assert_eq!(tree_rows(&[])[0].cells[0].text, t("card.no_structure"));
    }

    #[test]
    fn finished_works_are_only_in_the_journal() {
        let mut app = sample_app();
        app.project_page("crm-sync", 2);
        let view = app.win().map(|w| Structure.view(&app, w)).unwrap_or_default();
        let head_done = t("card.head_done");
        let at = view
            .rows
            .iter()
            .position(|r| r.cells.first().is_some_and(|c| c.text == head_done));
        let (above, below) = view.rows.split_at(at.unwrap_or_default());
        let name = "Import from a table";
        assert!(above.iter().all(|r| r.cells.iter().all(|c| c.text != name)));
        let finished: Vec<_> = below[1..].iter().flat_map(|r| &r.cells).map(|c| &c.text).collect();
        assert_eq!(finished, ["09.11", name, &t("card.work_done")]);
        assert_eq!(view.selectable(), above.len());
        assert_eq!(journal_rows(&[])[2].cells[0].text, t("card.no_done"));
    }

    #[test]
    fn journal_rows_show_date_name_and_state_for_a_stub() {
        let work = |date: &str, name: &str| DoneWork {
            date: date.to_owned(),
            name: name.to_owned(),
            unit: "U-1".to_owned(),
            outcome: "merged".to_owned(),
        };
        let rows = journal_rows(&[work("01.02", "One"), work("03.04", "Two")]);
        let shown: Vec<Vec<_>> = rows[2..]
            .iter()
            .map(|r| r.cells.iter().map(|c| c.text.as_str()).collect())
            .collect();
        let done = t("card.work_done");
        assert_eq!(
            shown,
            [["01.02", "One", done.as_str()], ["03.04", "Two", done.as_str()]]
        );
    }

    #[test]
    fn journal_rows_show_the_label_of_each_outcome() {
        let work = |outcome: &str| DoneWork {
            date: "01.02".to_owned(),
            name: outcome.to_owned(),
            unit: "U-1".to_owned(),
            outcome: outcome.to_owned(),
        };
        let done = ["merged", "done", "removed", "postponed"].map(work);
        let rows = journal_rows(&done);
        let states: Vec<_> = rows[2..].iter().map(|r| r.cells[2].text.clone()).collect();
        let (done, removed, postponed) = (t("card.work_done"), t("card.work_removed"), t("card.work_postponed"));
        assert_eq!(states, [done.clone(), done, removed, postponed]);
    }

    #[test]
    fn enter_opens_a_work_and_explains_the_state_of_a_section() {
        let mut app = sample_app();
        app.project_page("crm-sync", 2);
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        assert_eq!(app.toast, Some(t("card.section_state")));
        assert_eq!(app.stack.len(), 2);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let page = Page::Work {
            project: "crm-sync".to_owned(),
            work: "contact-channels".to_owned(),
        };
        assert_eq!(app.win().map(|w| &w.page), Some(&page));
    }

    #[test]
    fn selection_moves_from_tree_rows_to_journal_rows_and_enter_opens_the_unit() {
        let mut app = sample_app();
        app.project_page("crm-sync", 2);
        let tree = entries(&app.source.structure("crm-sync").parts).len();
        let keys = vec![KeyCode::Down; tree];
        press(&mut app, &keys);
        assert_eq!(app.win().map(|w| w.sel), Some(tree));
        press(&mut app, &[KeyCode::Enter]);
        let unit = app.source.structure("crm-sync").done[0].unit.clone();
        let page = Page::Work {
            project: "crm-sync".to_owned(),
            work: unit,
        };
        assert_eq!(app.win().map(|w| &w.page), Some(&page));
    }
}
