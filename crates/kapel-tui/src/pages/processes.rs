//! The processes page: the machines with their load, the live jobs and merges, the journal (R-120).

use crate::app::App;
use crate::data::processes::{Job, JobState, Machine};
use crate::data::sessions::{SessionInfo, SessionState};
use crate::draw::rows::{Align, Cell, Row, Table, blank, c, cols, cs, head, item, text};
use crate::draw::view::{View, hints};
use crate::draw::widgets::width;
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

pub(crate) mod run;

/// Busy places, memory and processor between the machine and its state.
fn machine_table() -> Table {
    let mids = [(7, Align::Right), (11, Align::Right), (4, Align::Right)];
    Table::new(&[], &mids, 10)
}

fn machine_row(machine: &Machine) -> Row {
    let (state, style) = if machine.withdrawn {
        ("processes.state_withdrawn", theme::dim())
    } else {
        match machine.busy {
            Some(0) => ("processes.state_free", theme::text()),
            Some(_) => ("processes.state_busy", theme::bright()),
            None => ("", theme::text()),
        }
    };
    let state = if state.is_empty() { String::new() } else { t(state) };
    let places = machine.busy.zip(machine.slots);
    let memory = machine.mem_used_gb.zip(machine.mem_total_gb).map(|(used, total)| {
        let (used, total) = (used.to_string(), total.to_string());
        fill("processes.memory", &[("used", &used), ("total", &total)])
    });
    item(vec![
        c(&machine.name),
        c(places
            .map(|(busy, slots)| format!("{busy} / {slots}"))
            .unwrap_or_default()),
        c(memory.unwrap_or_default()),
        c(machine.cpu_percent.map(|p| format!("{p}%")).unwrap_or_default()),
        cs(state, style),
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

/// A longer reason would push the time out of the row, so it gets a line of its own.
const INLINE_REASON: u16 = 32;

fn reason_of(job: &Job) -> Option<&str> {
    job.waits.as_deref().filter(|_| job.state == JobState::Queued)
}

/// The state of a job as drawn: a waiting job with a short known reason shows it after the state.
pub(crate) fn state_text(job: &Job) -> String {
    match reason_of(job) {
        Some(reason) if width(reason) <= INLINE_REASON => format!("{}: {reason}", job.state.label()),
        _ => job.state.label(),
    }
}

/// The line under a job that holds a reason too long for its state.
pub(crate) fn reason_row(job: &Job) -> Option<Row> {
    let long = reason_of(job).filter(|reason| width(reason) > INLINE_REASON);
    long.map(|reason| text(format!("    {reason}")))
}

/// The width of the state column: the usual one, or that of the longest state of these jobs.
pub(crate) fn state_width<'a>(jobs: impl IntoIterator<Item = &'a Job>) -> u16 {
    let widths = jobs.into_iter().map(|j| width(&state_text(j)));
    widths.fold(10, u16::max)
}

/// The project, the machine and the time between the job and its state.
fn job_table(state: u16) -> Table {
    let mids = [(10, Align::Left), (14, Align::Left), (6, Align::Right)];
    Table::new(&[], &mids, state)
}

fn job_cells(job: &Job) -> Vec<Cell> {
    let style = match job.state {
        JobState::Active | JobState::Failed => theme::bright(),
        JobState::Queued => theme::text(),
        JobState::Done => theme::dim(),
    };
    let state = cs(state_text(job), style);
    vec![c(&job.what), c(&job.project), c(&job.device), c(&job.time), state]
}

/// The running then waiting jobs and merges: the order of their selectable rows.
fn live_jobs(jobs: &[Job]) -> Vec<&Job> {
    let mut live: Vec<&Job> = jobs.iter().filter(|j| j.state.live()).collect();
    live.sort_by_key(|j| j.state != JobState::Active);
    live
}

/// The running then waiting jobs and merges, each with the lines under it, then the journal of
/// finished and failed ones.
fn job_rows(jobs: &[Job], under: impl Fn(&Job) -> Vec<Row>) -> Vec<Row> {
    let names = [
        "processes.col_job",
        "processes.col_project",
        "processes.col_machine",
        "processes.col_time",
        "processes.col_state",
    ]
    .map(t);
    let table = job_table(state_width(jobs));
    let columns = cols(&table, &names.each_ref().map(String::as_str));
    let mut rows = vec![blank(), head(t("processes.head_jobs")), columns];
    for job in live_jobs(jobs) {
        rows.push(item(job_cells(job)).t(&table));
        rows.extend(reason_row(job));
        rows.extend(under(job));
    }
    rows.extend([blank(), head(t("processes.head_journal"))]);
    rows.extend(finished(jobs).map(|j| item(job_cells(j)).t(&table)));
    rows
}

/// The finished and failed jobs in journal order: the selectable rows after the live ones.
fn finished(jobs: &[Job]) -> impl Iterator<Item = &Job> {
    jobs.iter().filter(|j| !j.state.live())
}

/// The selected journal job that is not a merge: only a selection past the live rows reaches it.
fn journal_job(jobs: &[Job], index: usize) -> Option<&Job> {
    let index = index.checked_sub(live_jobs(jobs).len())?;
    finished(jobs).nth(index).filter(|j| !j.merge)
}

/// The id of the unfinished session of the live job at this place.
fn session_of(jobs: &[Job], sessions: &[SessionInfo], index: usize) -> Option<String> {
    let id = live_jobs(jobs).get(index)?.session.as_deref()?;
    let found = sessions.iter().find(|s| s.id == id && s.state != SessionState::Done);
    found.map(|s| s.id.clone())
}

/// The live job at this place unless it is a merge: without a session it opens in place.
fn plain_job(jobs: &[Job], index: usize) -> Option<&Job> {
    live_jobs(jobs).get(index).copied().filter(|j| !j.merge)
}

/// The page.
pub struct Processes;

impl PageImpl for Processes {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("processes.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let mut rows = rows_of(&app.source.machines());
        let under = |job: &Job| run::under(app, win, job);
        rows.extend(job_rows(&app.source.jobs(), under));
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("processes.hint_select")),
                ("Enter", &t("processes.hint_open")),
                ("Esc", &t("processes.hint_close")),
            ]),
            ..View::default()
        }
    }

    /// The machines come first among the selectable rows, then the live jobs.
    fn enter(&self, app: &mut App, win: &Win) {
        let mut machines = app.source.machines();
        if win.sel < machines.len() {
            app.open(Page::Device(machines.swap_remove(win.sel).name));
            return;
        }
        let index = win.sel - machines.len();
        let jobs = app.source.jobs();
        if let Some(id) = session_of(&jobs, &app.source.sessions(), index) {
            app.open_session(&id);
        } else if let Some(job) = plain_job(&jobs, index) {
            run::toggle(app, job);
        } else if let Some(job) = journal_job(&jobs, index) {
            let (project, run) = (job.project.clone(), job.id.clone());
            app.open(Page::Run { project, run });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::data::sessions::Place;
    use crate::data::sessions::tests::session;
    use crate::draw::rows::Kind;
    use crate::draw::table::draw_row;
    use crate::draw::window::Frame;
    use crate::shot::{press, sample_app};
    use ratatui::buffer::Buffer;
    use ratatui::crossterm::event::KeyCode;
    use ratatui::layout::Rect;

    /// The lines of the table rows as drawn in a wide window.
    pub(crate) fn drawn(rows: &[Row]) -> Vec<String> {
        let line = |row| {
            let mut buf = Buffer::empty(Rect::new(0, 0, 94, 1));
            draw_row(&mut buf, &Frame { cx0: 1, cx1: 90 }, 0, row, false);
            let line: String = (0..94).map(|x| buf[(x, 0)].symbol()).collect();
            line.trim_end().to_owned()
        };
        let table = rows.iter().filter(|r| matches!(r.kind, Kind::Item | Kind::Info));
        table.map(line).collect()
    }

    #[test]
    fn a_long_reason_stands_under_its_job_and_the_time_stays_in_the_row() {
        let mut jobs = sample_app().source.jobs();
        jobs.retain(|j| j.id == "207");
        let reason = "no device had a place for the run: the run limiter was busy, step test";
        jobs[0].waits = Some(reason.to_owned());
        jobs[0].time = "12 min".to_owned();
        let rows = job_rows(&jobs, |_| Vec::new());
        let lines = drawn(&rows);
        assert!(lines[0].contains("12 min"), "{lines:?}");
        assert!(
            rows.iter()
                .any(|row| row.cells.iter().any(|cell| cell.text.ends_with(reason)))
        );
    }

    #[test]
    fn a_waiting_job_shows_why_it_waits() {
        let mut jobs = sample_app().source.jobs();
        jobs.retain(|j| j.id == "207" || j.id == "208");
        jobs[0].waits = Some("limiter busy".to_owned());
        let lines = drawn(&job_rows(&jobs, |_| Vec::new()));
        let queued = JobState::Queued.label();
        assert!(lines[0].ends_with(&format!("—   {queued}: limiter busy")), "{lines:?}");
        assert!(lines[1].ends_with(&format!(" {queued}")), "{lines:?}");
        jobs[0].state = JobState::Active;
        assert_eq!(state_text(&jobs[0]), JobState::Active.label());
        assert_eq!(state_width(&jobs[1..]), 10);
    }

    #[test]
    fn every_machine_is_a_row_with_its_load_and_state() {
        let app = sample_app();
        let rows = rows_of(&app.source.machines());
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
        let unknown = Machine {
            name: "m".to_owned(),
            busy: None,
            slots: None,
            mem_used_gb: None,
            mem_total_gb: None,
            cpu_percent: None,
            withdrawn: false,
        };
        let cells = machine_row(&unknown).cells;
        assert!(cells[1..].iter().all(|c| c.text.is_empty()));
    }

    #[test]
    fn live_jobs_stand_below_the_machines_and_finished_ones_in_the_journal() {
        let app = sample_app();
        let rows = Processes.view(&app, &Win::new(Page::Processes)).rows;
        let journal = t("processes.head_journal");
        let split = rows
            .iter()
            .position(|r| r.kind == Kind::Head && r.cells[0].text == journal);
        let (above, below) = rows.split_at(split.unwrap_or(0));
        let names = |rows: &[Row], kind| -> Vec<String> {
            let own = rows.iter().filter(|r| r.kind == kind);
            own.map(|r| format!("{} {}", r.cells[1].text, r.cells[0].text))
                .collect()
        };
        assert_eq!(
            names(above, Kind::Item)[3..],
            [
                "shop-bot cart tests",
                "shop-bot return check",
                "shop-bot merge fix-cart into main",
                "crm-sync import tests",
                "shop-bot full test suite",
                "shop-bot payment check",
                "crm-sync full test suite",
            ]
        );
        assert_eq!(
            names(below, Kind::Item),
            [
                "shop-bot build of main",
                "shop-bot payment tests",
                "crm-sync build of main"
            ]
        );
        let first = above.iter().filter(|r| r.kind == Kind::Item).nth(3);
        let cells: Option<Vec<&str>> = first.map(|r| r.cells.iter().map(|c| c.text.as_str()).collect());
        let active = JobState::Active.label();
        let expected = vec!["cart tests", "shop-bot", "desk-linux", "4 min", &active];
        assert_eq!(cells, Some(expected));
    }

    #[test]
    fn enter_on_a_machine_opens_its_device_page() {
        let mut app = sample_app();
        app.go(Page::Processes);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let device = Page::Device("console-linux".to_owned());
        assert_eq!(app.win().map(|w| &w.page), Some(&device));
        press(&mut app, &[KeyCode::Esc]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Processes));
    }

    #[test]
    fn enter_on_a_job_opens_its_live_session() {
        let mut app = sample_app();
        app.go(Page::Processes);
        press(&mut app, &[KeyCode::Down; 6]);
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.stack.is_empty());
        assert_eq!(app.session.as_deref(), Some("crm-sync"));
    }

    #[test]
    fn enter_on_a_job_without_a_session_opens_it_in_place_and_closes_it_again() {
        let mut app = sample_app();
        app.go(Page::Processes);
        let rows = |app: &App| app.win().map(|w| Processes.view(app, w).rows).unwrap_or_default();
        let closed = drawn(&rows(&app));
        press(&mut app, &[KeyCode::Down; 4]);
        press(&mut app, &[KeyCode::Enter]);
        let open = drawn(&rows(&app));
        assert_eq!(open.len(), closed.len() + 6);
        let at = closed.iter().position(|line| line.contains("return check"));
        let under = at.and_then(|at| open.get(at + 4));
        assert!(
            under.is_some_and(|line| line.contains("a paid order is returned")),
            "{open:?}"
        );
        let selectable = |app: &App| app.win().map(|w| Processes.view(app, w).selectable());
        assert_eq!(selectable(&app), Some(13));
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(drawn(&rows(&app)), closed);
        let jobs = app.source.jobs();
        assert_eq!(plain_job(&jobs, 1).map(|j| j.id.as_str()), Some("209"));
        assert_eq!(plain_job(&jobs, 2), None, "a merge");
    }

    #[test]
    fn enter_on_a_finished_row_opens_its_run_page_but_not_a_merge() {
        let mut app = sample_app();
        app.go(Page::Processes);
        press(&mut app, &[KeyCode::Down; 10]);
        press(&mut app, &[KeyCode::Enter]);
        let top = app.win().map(|w| w.page.clone());
        let (project, run) = ("shop-bot".to_owned(), "204".to_owned());
        assert_eq!(top, Some(Page::Run { project, run }));
        let mut jobs = app.source.jobs();
        let live = live_jobs(&jobs).len();
        assert_eq!(journal_job(&jobs, live - 1), None, "a live row");
        assert_eq!(journal_job(&jobs, live + 3), None, "past the journal");
        jobs.iter_mut().for_each(|j| j.merge = !j.state.live());
        assert_eq!(journal_job(&jobs, live), None, "a merge");
    }

    #[test]
    fn a_finished_session_is_not_opened() {
        let jobs = sample_app().source.jobs();
        let mut own = session("shop-bot", Place::Central, None);
        let found = session_of(&jobs, std::slice::from_ref(&own), 0);
        assert_eq!(found.as_deref(), Some("shop-bot"));
        own.state = SessionState::Done;
        assert_eq!(session_of(&jobs, &[own], 0), None);
    }
}
