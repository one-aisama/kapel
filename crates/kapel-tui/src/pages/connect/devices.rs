//! The Devices tab of the connect page: the devices and the row to connect one (R-120, R-122).

use crate::app::App;
use crate::data::devices::DeviceInfo;
use crate::draw::rows::{Align, Row, Table, c, cols, cs, item, matches, row_text};
use crate::draw::view::View;
use crate::pages::device::state_of;
use crate::pages::device_new::DeviceForm;
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// System, busy places and memory between the device and its state.
fn table() -> Table {
    let mids = [(9, Align::Left), (7, Align::Right), (11, Align::Right)];
    Table::new(&[], &mids, 10)
}

fn row_of(device: &DeviceInfo) -> Row {
    let (state, style) = state_of(device);
    let places = device.busy.zip(device.slots);
    let places = places.map(|(busy, slots)| format!("{busy} / {slots}"));
    let memory = device.mem_used_gb.zip(device.mem_total_gb).map(|(used, total)| {
        let (used, total) = (used.to_string(), total.to_string());
        fill("connect.memory", &[("used", &used), ("total", &total)])
    });
    item(vec![
        c(&device.name),
        c(&device.os),
        c(places.unwrap_or_default()),
        c(memory.unwrap_or_default()),
        cs(t(state), style),
    ])
    .t(&table())
}

/// The devices that pass the search, each with its name and row.
fn shown(app: &App, win: &Win) -> Vec<(String, Row)> {
    let devices = app.source.devices().into_iter();
    devices
        .map(|d| {
            let row = row_of(&d);
            (d.name, row)
        })
        .filter(|(_, row)| matches(&win.query, &row_text(row)))
        .collect()
}

/// The tab.
pub struct Devices;

impl PageImpl for Devices {
    fn view(&self, app: &App, win: &Win) -> View {
        let names = [
            "connect.col_device",
            "connect.col_os",
            "connect.col_places",
            "connect.col_memory",
            "connect.col_state",
        ]
        .map(t);
        let mut rows = vec![cols(&table(), &names.each_ref().map(String::as_str))];
        rows.extend(shown(app, win).into_iter().map(|(_, row)| row));
        rows.push(item(vec![cs(t("connect.new_device"), theme::bright())]));
        View {
            rows,
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        // The position after the shown devices is the row of a new one.
        match shown(app, win).into_iter().nth(win.sel) {
            Some((name, _)) => app.open(Page::Device(name)),
            None => {
                app.pages.device_form = DeviceForm::default();
                app.open(Page::DeviceNew);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::devices::Presence;
    use crate::shot::{press, sample_app, typed};
    use ratatui::crossterm::event::KeyCode;

    fn page() -> App {
        let mut app = sample_app();
        app.go(Page::Connect);
        app
    }

    /// The cells of every selectable row of the tab.
    fn texts(app: &App) -> Vec<Vec<String>> {
        let view = app.win().map(|w| Devices.view(app, w)).unwrap_or_default();
        let items = view.rows.into_iter().skip(1);
        items.map(|r| r.cells.into_iter().map(|c| c.text).collect()).collect()
    }

    #[test]
    fn rows_show_every_device_and_end_with_the_new_one() {
        let mut app = page();
        assert_eq!(app.source.withdraw_device("laptop-windows"), Ok(Some(1)));
        let rows = texts(&app);
        let names: Vec<_> = rows.iter().map(|cells| cells[0].clone()).collect();
        let new = t("connect.new_device");
        assert_eq!(names, ["desk-linux", "console-linux", "laptop-windows", &new]);
        let memory = fill("connect.memory", &[("used", "31"), ("total", "62")]);
        let online = t("connect.state_online");
        assert_eq!(rows[0], ["desk-linux", "Linux", "2 / 16", &memory, &online]);
        assert_eq!(rows[2].last(), Some(&t("connect.state_withdrawn")));
    }

    #[test]
    fn unknown_figures_stay_empty() {
        let mut device = page().source.devices().remove(0);
        (device.slots, device.mem_total_gb) = (None, None);
        let cells = row_of(&device).cells;
        assert!(cells[2].text.is_empty() && cells[3].text.is_empty());
    }

    #[test]
    fn a_row_shows_that_a_device_is_checked_or_vanished() {
        let mut device = page().source.devices().remove(0);
        let cases = [
            (Presence::Checking, "connect.state_checking"),
            (Presence::Vanished, "connect.state_vanished"),
        ];
        for (presence, key) in cases {
            device.presence = presence;
            let cells = row_of(&device).cells;
            assert_eq!(cells.last().map(|c| c.text.clone()), Some(t(key)));
        }
    }

    #[test]
    fn enter_opens_the_found_device() {
        let mut app = page();
        press(&mut app, &[KeyCode::Char('/')]);
        typed(&mut app, "CONSOLE");
        press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
        let device = Page::Device("console-linux".to_owned());
        assert_eq!(app.win().map(|w| &w.page), Some(&device));
    }

    #[test]
    fn the_last_row_opens_an_empty_new_device_page() {
        let mut app = page();
        app.pages.device_form.fields.push("old".to_owned());
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::DeviceNew));
        assert!(app.pages.device_form.fields.is_empty());
    }
}
