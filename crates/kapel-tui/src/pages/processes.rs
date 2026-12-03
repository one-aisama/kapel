//! The processes page: the machines with their busy places, memory, processor and state (R-120).

use crate::app::App;
use crate::data::processes::Machine;
use crate::draw::rows::{Align, Row, Table, c, cols, cs, head, item};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// Busy places, memory and processor between the machine and its state.
fn machine_table() -> Table {
    let mids = [(7, Align::Right), (11, Align::Right), (4, Align::Right)];
    Table::new(&[], &mids, 10)
}

fn machine_row(machine: &Machine) -> Row {
    let (state, style) = if machine.withdrawn {
        ("processes.state_withdrawn", theme::dim())
    } else if machine.busy > 0 {
        ("processes.state_busy", theme::bright())
    } else {
        ("processes.state_free", theme::text())
    };
    let (used, total) = (machine.mem_used_gb.to_string(), machine.mem_total_gb.to_string());
    item(vec![
        c(&machine.name),
        c(format!("{} / {}", machine.busy, machine.slots)),
        c(fill("processes.memory", &[("used", &used), ("total", &total)])),
        c(format!("{}%", machine.cpu_percent)),
        cs(t(state), style),
    ])
    .t(&machine_table())
}

/// The heading, the column names and one row per machine.
fn rows_of(machines: &[Machine]) -> Vec<Row> {
    let names = [
        "processes.col_machine",
        "processes.col_places",
        "processes.col_memory",
        "processes.col_processor",
        "processes.col_state",
    ]
    .map(t);
    let columns = cols(&machine_table(), &names.each_ref().map(String::as_str));
    let mut rows = vec![head(t("processes.head_machines")), columns];
    rows.extend(machines.iter().map(machine_row));
    rows
}

/// The page.
pub struct Processes;

impl PageImpl for Processes {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("processes.crumb")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        View {
            rows: rows_of(&app.source.machines()),
            hints: hints(&[("Esc", &t("processes.hint_close"))]),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::Kind;
    use crate::pages::Page;
    use crate::shot::sample_app;

    #[test]
    fn every_machine_is_a_row_with_its_load_and_state() {
        let app = sample_app();
        let rows = Processes.view(&app, &Win::new(Page::Processes)).rows;
        let items = rows.iter().filter(|r| r.kind == Kind::Item);
        let cells: Vec<Vec<&str>> = items
            .map(|r| r.cells.iter().map(|c| c.text.as_str()).collect())
            .collect();
        let memory = |used, total| fill("processes.memory", &[("used", used), ("total", total)]);
        let (desk, console, laptop) = (memory("31", "62"), memory("9", "16"), memory("7", "16"));
        let (busy, free) = (t("processes.state_busy"), t("processes.state_free"));
        assert_eq!(
            cells,
            [
                ["desk-linux", "2 / 16", &desk, "22%", &busy],
                ["console-linux", "2 / 6", &console, "41%", &busy],
                ["laptop-windows", "0 / 1", &laptop, "12%", &free],
            ]
        );
        let mut machines = app.source.machines();
        machines.iter_mut().for_each(|m| m.withdrawn = true);
        let withdrawn = Some(t("processes.state_withdrawn"));
        let first = rows_of(&machines).into_iter().find(|r| r.kind == Kind::Item);
        assert_eq!(first.and_then(|r| r.state().map(|c| c.text.clone())), withdrawn);
    }
}
