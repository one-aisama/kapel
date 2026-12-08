//! The device page: the details of a device and the jobs on it (R-120, R-122).

use crate::app::App;
use crate::data::Refusal;
use crate::data::devices::{DeviceInfo, Presence};
use crate::data::processes::{Job, JobState};
use crate::draw::rows::{Align, Row, Table, blank, c, cs, head, info, item, kv, kv_styled, text};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;
use ratatui::style::Style;

/// The locale key of the state of the device and its style.
pub(crate) fn state_of(device: &DeviceInfo) -> (&'static str, Style) {
    if device.withdrawn {
        return ("connect.state_withdrawn", theme::dim());
    }
    match device.presence {
        Presence::Online => ("connect.state_online", theme::bright()),
        Presence::Checking => ("connect.state_checking", theme::text()),
        Presence::Vanished => ("connect.state_vanished", theme::dim()),
        Presence::Unknown => ("connect.state_unknown", theme::dim()),
    }
}

/// The memory of the device: used of total, or the total alone when the used figure is unknown.
pub(crate) fn memory_text(device: &DeviceInfo) -> String {
    let total = device.mem_total_gb.map(|total| total.to_string());
    match (device.mem_used_gb, total) {
        (Some(used), Some(total)) => fill("connect.memory", &[("used", &used.to_string()), ("total", &total)]),
        (None, Some(total)) => fill("connect.memory_total", &[("total", &total)]),
        _ => String::new(),
    }
}

/// The state and the properties of the device.
pub(crate) fn detail_rows(device: &DeviceInfo) -> Vec<Row> {
    let (state, style) = state_of(device);
    let places = device.busy.zip(device.slots);
    let places = places.map(|(busy, slots)| format!("{busy} / {slots}"));
    let memory = memory_text(device);
    let processor = device.cpu_percent.map(|percent| format!("{percent}%"));
    let kind = if device.cloud {
        "connect.kind_cloud"
    } else {
        "connect.kind_own"
    };
    let mut rows = vec![kv_styled(&t("connect.device_state"), t(state), style)];
    let values = [
        ("connect.device_address", device.address.clone()),
        ("connect.device_user", device.user.clone()),
        ("connect.device_key", device.key_path.clone()),
        ("connect.device_os", device.os.clone()),
        ("connect.device_places", places.unwrap_or_default()),
        ("connect.device_memory", memory),
        ("connect.device_processor", processor.unwrap_or_default()),
        ("connect.device_programs", device.programs.join(", ")),
        ("connect.device_projects", device.projects.join(", ")),
        ("connect.device_kind", t(kind)),
    ];
    rows.extend(values.map(|(key, value)| kv(&t(key), value)));
    rows
}

/// The heading and the jobs on the device, or the text that there are none.
fn job_rows(jobs: &[Job], device: &str) -> Vec<Row> {
    let table = Table::new(&[], &[(10, Align::Left), (6, Align::Right)], 10);
    let own = jobs.iter().filter(|j| j.device == device);
    let mut rows: Vec<Row> = own
        .map(|job| {
            let style = match job.state {
                JobState::Active | JobState::Failed => theme::bright(),
                JobState::Queued => theme::text(),
                JobState::Done => theme::dim(),
            };
            let state = cs(job.state.label(), style);
            info(vec![c(&job.what), c(&job.project), c(&job.time), state]).t(&table)
        })
        .collect();
    if rows.is_empty() {
        rows.push(text(t("connect.no_device_jobs")));
    }
    rows.splice(0..0, [blank(), head(t("connect.head_device_jobs"))]);
    rows
}

/// The text after a withdrawal, with the number of moved jobs only when it is known.
fn withdrawn_text(moved: Option<usize>) -> String {
    match moved {
        Some(count) => fill("connect.withdrawn", &[("count", &count.to_string())]),
        None => t("connect.withdrawn_uncounted"),
    }
}

/// Withdraws the device on the second press and says how many jobs moved, if known.
fn withdraw(app: &mut App, name: &str) {
    if is_withdrawn(app, name) {
        app.say(t("connect.already_withdrawn"));
        return;
    }
    if !app.dangerous("connect.confirm_withdraw") {
        return;
    }
    match app.source.withdraw_device(name) {
        Ok(moved) => app.say(withdrawn_text(moved)),
        Err(Refusal::Already) => app.say(t("connect.already_withdrawn")),
        Err(_) => app.say(t("connect.withdraw_refused")),
    }
}

/// Whether the device with this name is withdrawn.
fn is_withdrawn(app: &App, name: &str) -> bool {
    let devices = app.source.devices();
    devices.iter().any(|d| d.name == name && d.withdrawn)
}

/// Brings a withdrawn device back and says so; a connected device is left alone.
fn reconnect(app: &mut App, name: &str) {
    if !is_withdrawn(app, name) {
        return;
    }
    match app.source.reconnect_device(name) {
        Ok(()) => app.say(t("connect.reconnected")),
        Err(_) => app.say(t("connect.reconnect_refused")),
    }
}

/// Changes the places of the device by one, never below 1, and says so.
fn change_places(app: &mut App, name: &str, up: bool) {
    let slots = app
        .source
        .devices()
        .into_iter()
        .find(|d| d.name == name)
        .and_then(|d| d.slots);
    let known = app
        .source
        .machines()
        .into_iter()
        .find(|m| m.name == name)
        .and_then(|m| m.slots);
    let Some(current) = slots.or(known) else {
        app.say(t("connect.places_refused"));
        return;
    };
    let places = if up {
        current + 1
    } else {
        current.saturating_sub(1).max(1)
    };
    match app.source.set_places(name, places) {
        Ok(()) => app.say(fill("connect.places_set", &[("places", &places.to_string())])),
        Err(_) => app.say(t("connect.places_refused")),
    }
}

/// The names of the projects the owner has.
fn project_names(app: &App) -> Vec<String> {
    app.source.projects().into_iter().map(|p| p.name).collect()
}

/// Opens the list of the projects with the admitted ones marked.
fn open_chooser(app: &mut App, name: &str) {
    let devices = app.source.devices();
    let marked = devices.iter().find(|d| d.name == name).map(|d| d.projects.clone());
    if let Some(w) = app.win_mut() {
        w.peek = true;
        w.sel = 0;
        w.open = marked.unwrap_or_default().into_iter().collect();
    }
}

/// Marks or unmarks the project under the cursor.
fn toggle(app: &mut App, sel: usize) {
    let name = project_names(app).into_iter().nth(sel);
    if let (Some(name), Some(w)) = (name, app.win_mut())
        && !w.open.remove(&name)
    {
        w.open.insert(name);
    }
}

/// Sends the marked projects as the admission of the device and closes the list.
fn admit(app: &mut App, win: &Win, name: &str) {
    let chosen: Vec<String> = project_names(app)
        .into_iter()
        .filter(|p| win.open.contains(p))
        .collect();
    match app.source.admit_device(name, &chosen) {
        Ok(()) => app.say(t("connect.admitted")),
        Err(_) => app.say(t("connect.admit_refused")),
    }
    if let Some(w) = app.win_mut() {
        w.peek = false;
    }
}

/// The list of the projects with a mark before each name.
fn chooser_view(app: &App, win: &Win) -> View {
    let mut rows = vec![head(t("connect.head_choose"))];
    for name in project_names(app) {
        let mark = if win.open.contains(&name) { "[x]" } else { "[ ]" };
        rows.push(item(vec![c(&format!("{mark} {name}"))]));
    }
    let (mark, send, back) = (t("connect.hint_mark"), t("connect.hint_admit"), t("connect.hint_back"));
    View {
        rows,
        hints: hints(&[
            ("↑↓", &t("connect.hint_select")),
            ("Space", &mark),
            ("Enter", &send),
            ("Esc", &back),
        ]),
        ..View::default()
    }
}

/// The page.
pub struct Device;

impl PageImpl for Device {
    fn crumb(&self, _app: &App, win: &Win, _top: bool) -> String {
        match &win.page {
            Page::Device(name) => name.clone(),
            _ => String::new(),
        }
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Device(name) = &win.page else {
            return View::default();
        };
        let Some(device) = app.source.devices().into_iter().find(|d| d.name == *name) else {
            return View::default();
        };
        if win.peek {
            return chooser_view(app, win);
        }
        let mut rows = detail_rows(&device);
        rows.extend(job_rows(&app.source.jobs(), name));
        let scroll = t("connect.hint_scroll");
        let withdraw = t("connect.hint_withdraw");
        let reconnect = t("connect.hint_reconnect");
        let back = t("connect.hint_back");
        let places = t("connect.hint_places");
        let choose = t("connect.hint_choose");
        let mut keys: Vec<(&str, &str)> = vec![("↑↓", &scroll), ("+/-", &places), ("p", &choose), ("v", &withdraw)];
        if device.withdrawn {
            keys.push(("r", &reconnect));
        }
        keys.push(("Esc", &back));
        View {
            rows,
            hints: hints(&keys),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if let (Page::Device(name), true) = (&win.page, win.peek) {
            admit(app, win, name);
        }
    }

    fn action(&self, app: &mut App, win: &Win, key: char) {
        match &win.page {
            Page::Device(_) if win.peek && key == ' ' => toggle(app, win.sel),
            Page::Device(name) if !win.peek && key == 'p' => open_chooser(app, name),
            Page::Device(name) if key == 'v' => withdraw(app, name),
            Page::Device(name) if key == 'r' => reconnect(app, name),
            Page::Device(name) if key == '+' || key == '-' => change_places(app, name, key == '+'),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// The cells of every row of the page of the device.
    fn texts(app: &App, name: &str) -> Vec<Vec<String>> {
        let view = Device.view(app, &Win::new(Page::Device(name.to_owned())));
        let rows = view.rows.into_iter();
        rows.map(|r| r.cells.into_iter().map(|c| c.text).collect()).collect()
    }

    #[test]
    fn the_page_shows_the_details_and_the_jobs_of_the_device() {
        let app = sample_app();
        let rows = texts(&app, "desk-linux");
        assert_eq!(rows[0], [t("connect.device_state"), t("connect.state_online")]);
        assert_eq!(rows[1], [t("connect.device_address"), "desk-linux.local".to_owned()]);
        assert_eq!(rows[5], [t("connect.device_places"), "2 / 16".to_owned()]);
        assert_eq!(rows[10], [t("connect.device_kind"), t("connect.kind_own")]);
        assert_eq!(rows[12], [t("connect.head_device_jobs")]);
        let jobs: Vec<_> = rows[13..].iter().map(|cells| cells[0].as_str()).collect();
        let expected = [
            "cart tests",
            "merge fix-cart into main",
            "payment check",
            "build of main",
        ];
        assert_eq!(jobs, expected);
        let active = JobState::Active.label();
        assert_eq!(rows[13], ["cart tests", "shop-bot", "4 min", &active]);
    }

    #[test]
    fn a_cloud_device_shows_its_kind_and_programs() {
        let mut device = sample_app().source.devices().remove(0);
        device.cloud = true;
        let rows = detail_rows(&device);
        assert_eq!(rows[10].cells[1].text, t("connect.kind_cloud"));
        assert_eq!(rows[8].cells[1].text, device.programs.join(", "));
    }

    #[test]
    fn unknown_figures_stay_empty() {
        let mut device = sample_app().source.devices().remove(0);
        (device.busy, device.mem_used_gb, device.cpu_percent) = (None, None, None);
        device.mem_total_gb = None;
        let rows = detail_rows(&device);
        assert!(rows[5..8].iter().all(|row| row.cells[1].text.is_empty()));
        let uncounted = t("connect.withdrawn_uncounted");
        assert_ne!(uncounted, "connect.withdrawn_uncounted");
        assert_eq!(withdrawn_text(None), uncounted);
    }

    #[test]
    fn a_device_outside_the_pool_is_not_shown_as_online() {
        let mut device = sample_app().source.devices().remove(0);
        let cases = [
            (Presence::Checking, "connect.state_checking"),
            (Presence::Vanished, "connect.state_vanished"),
            (Presence::Unknown, "connect.state_unknown"),
        ];
        for (presence, key) in cases {
            device.presence = presence;
            assert_ne!(t(key), key);
            assert_ne!(t(key), t("connect.state_online"));
            assert_eq!(detail_rows(&device)[0].cells[1].text, t(key));
        }
        device.withdrawn = true;
        let shown = &detail_rows(&device)[0].cells[1].text;
        assert_eq!(*shown, t("connect.state_withdrawn"));
    }

    #[test]
    fn withdraw_needs_two_presses() {
        let mut app = sample_app();
        app.go(Page::Device("desk-linux".to_owned()));
        let withdrawn = |app: &App| app.source.devices().iter().any(|d| d.withdrawn);
        press(&mut app, &[KeyCode::Char('v')]);
        assert_eq!(app.confirm, Some(t("connect.confirm_withdraw")));
        assert!(!withdrawn(&app));
        press(&mut app, &[KeyCode::Char('v')]);
        assert!(withdrawn(&app));
        assert_eq!(app.toast, Some(fill("connect.withdrawn", &[("count", "3")])));
        press(&mut app, &[KeyCode::Char('v')]);
        assert_eq!(app.confirm, None);
        assert_eq!(app.toast, Some(t("connect.already_withdrawn")));
    }

    #[test]
    fn r_reconnects_a_withdrawn_device() {
        let mut app = sample_app();
        assert_eq!(app.source.withdraw_device("laptop-windows"), Ok(Some(1)));
        app.go(Page::Device("laptop-windows".to_owned()));
        let hinted = |app: &App| {
            let win = Win::new(Page::Device("laptop-windows".to_owned()));
            let hint = t("connect.hint_reconnect");
            format!("{:?}", Device.view(app, &win).hints).contains(&*hint)
        };
        assert!(hinted(&app));
        press(&mut app, &[KeyCode::Char('r')]);
        assert!(!is_withdrawn(&app, "laptop-windows"));
        assert_eq!(app.toast, Some(t("connect.reconnected")));
        assert!(!hinted(&app));
    }

    #[test]
    fn plus_and_minus_change_the_places_but_never_below_one() {
        let mut app = sample_app();
        app.go(Page::Device("laptop-windows".to_owned()));
        let slots = |app: &App| app.source.devices().remove(2).slots;
        press(&mut app, &[KeyCode::Char('+')]);
        assert_eq!(slots(&app), Some(2));
        assert_eq!(app.toast, Some(fill("connect.places_set", &[("places", "2")])));
        press(&mut app, &[KeyCode::Char('-'), KeyCode::Char('-')]);
        assert_eq!(slots(&app), Some(1));
        assert_eq!(app.toast, Some(fill("connect.places_set", &[("places", "1")])));
    }

    #[test]
    fn marking_a_project_and_confirming_admits_the_chosen_names() {
        let mut app = sample_app();
        app.go(Page::Device("laptop-windows".to_owned()));
        let admitted = |app: &App| app.source.devices().remove(2).projects;
        let names = project_names(&app);
        press(&mut app, &[KeyCode::Char('p'), KeyCode::Down, KeyCode::Char(' ')]);
        press(&mut app, &[KeyCode::Down, KeyCode::Char(' ')]);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(admitted(&app), [names[2].clone()]);
        assert_eq!(app.toast, Some(t("connect.admitted")));
        assert!(app.win().is_some_and(|w| !w.peek));
        let shown = texts(&app, "laptop-windows");
        assert_eq!(shown[9], [t("connect.device_projects"), names[2].clone()]);
    }

    #[test]
    fn r_does_nothing_on_a_connected_device() {
        let mut app = sample_app();
        app.go(Page::Device("desk-linux".to_owned()));
        press(&mut app, &[KeyCode::Char('r')]);
        assert_eq!((app.toast, app.confirm), (None, None));
    }

    #[test]
    fn a_device_without_jobs_says_so() {
        let mut app = sample_app();
        assert_eq!(app.source.withdraw_device("laptop-windows"), Ok(Some(1)));
        let rows = texts(&app, "laptop-windows");
        assert_eq!(rows[0], [t("connect.device_state"), t("connect.state_withdrawn")]);
        assert_eq!(rows.last(), Some(&vec![t("connect.no_device_jobs")]));
        assert!(texts(&app, "unknown").is_empty());
    }
}
