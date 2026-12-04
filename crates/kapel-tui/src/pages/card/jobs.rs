//! The Jobs tab of the project card: active and queued jobs, then the journal of done and failed ones (R-127).

use crate::app::App;
use crate::data::processes::{Job, JobState};
use crate::data::sessions::{SessionInfo, SessionState};
use crate::draw::rows::{Align, Cell, Row, Table, blank, c, cols, cs, head, info, item, text};
use crate::draw::view::View;
use crate::pages::processes::{state_text, state_width};
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

/// The number before the job, then the machine and the time before the state.
fn table(state: u16) -> Table {
    let mids = [(16, Align::Left), (6, Align::Right)];
    Table::new(&[3], &mids, state)
}

fn state_cell(job: &Job) -> Cell {
    let style = match job.state {
        JobState::Active | JobState::Failed => theme::bright(),
        JobState::Queued => theme::text(),
        JobState::Done => theme::dim(),
    };
    cs(state_text(job), style)
}

fn cells(job: &Job) -> Vec<Cell> {
    let state = state_cell(job);
    vec![c(&job.id), c(&job.what), c(&job.device), c(&job.time), state]
}

/// The active jobs of the project, then the queued ones: the order of the selectable rows.
fn live<'a>(jobs: &'a [Job], project: &str) -> Vec<&'a Job> {
    let own = jobs.iter().filter(|j| j.project == project && j.state.live());
    let mut live: Vec<_> = own.collect();
    live.sort_by_key(|j| j.state != JobState::Active);
    live
}

/// The heading and the column names of one of the two lists.
fn heading(title: &str, table: &Table) -> [Row; 2] {
    let keys = [
        "card.col_number",
        "card.col_job",
        "card.col_machine",
        "card.col_time",
        "card.col_state",
    ];
    let names = keys.map(t);
    [head(t(title)), cols(table, &names.each_ref().map(String::as_str))]
}

/// The live jobs, then the journal of done and failed ones.
fn job_rows(jobs: &[Job], project: &str) -> Vec<Row> {
    let table = table(state_width(jobs.iter().filter(|j| j.project == project)));
    let mut rows = Vec::from(heading("card.head_queue", &table));
    let running = live(jobs, project);
    if running.is_empty() {
        rows.push(text(t("card.no_jobs")));
    }
    rows.extend(running.into_iter().map(|j| item(cells(j)).t(&table)));
    rows.push(blank());
    rows.extend(heading("card.head_job_journal", &table));
    let before = rows.len();
    let finished = jobs.iter().filter(|j| j.project == project && !j.state.live());
    rows.extend(finished.map(|j| info(cells(j)).t(&table)));
    if rows.len() == before {
        rows.push(text(t("card.no_job_journal")));
    }
    rows
}

/// The id of the unfinished session of the selected live job.
fn session_of(jobs: &[Job], sessions: &[SessionInfo], project: &str, sel: usize) -> Option<String> {
    let id = live(jobs, project).get(sel)?.session.as_deref()?;
    let found = sessions.iter().find(|s| s.id == id && s.state != SessionState::Done);
    found.map(|s| s.id.clone())
}

/// The tab.
pub struct Jobs;

impl PageImpl for Jobs {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        View {
            rows: job_rows(&app.source.jobs(), name),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Page::Project(name) = &win.page else {
            return;
        };
        if let Some(id) = session_of(&app.source.jobs(), &app.source.sessions(), name, win.sel) {
            app.open_session(&id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::Place;
    use crate::data::sessions::tests::session;
    use crate::draw::rows::Kind;
    use crate::pages::processes::tests::drawn;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// The numbers of the job rows of one kind.
    fn numbers(rows: &[Row], kind: Kind) -> Vec<&str> {
        let own = rows.iter().filter(|r| r.kind == kind);
        own.map(|r| r.cells[0].text.as_str()).collect()
    }

    #[test]
    fn done_and_failed_jobs_are_only_in_the_journal() {
        let jobs = sample_app().source.jobs();
        let rows = job_rows(&jobs, "shop-bot");
        assert_eq!(numbers(&rows, Kind::Item), ["206", "209", "210", "207", "208"]);
        assert_eq!(numbers(&rows, Kind::Info), ["204", "203"]);
        let empty = job_rows(&jobs, "kapel");
        assert_eq!(empty[2].cells[0].text, t("card.no_jobs"));
        assert_eq!(empty[6].cells[0].text, t("card.no_job_journal"));
    }

    #[test]
    fn a_waiting_job_of_the_tab_shows_why_it_waits() {
        let mut jobs = sample_app().source.jobs();
        jobs.retain(|j| j.id == "207");
        jobs[0].waits = Some("limiter busy".to_owned());
        let lines = drawn(&job_rows(&jobs, "shop-bot"));
        let shown = format!("—   {}: limiter busy", JobState::Queued.label());
        assert!(lines[0].ends_with(&shown), "{lines:?}");
    }

    #[test]
    fn enter_opens_the_session_of_the_job() {
        let mut app = sample_app();
        app.project_page("crm-sync", 3);
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert!(app.stack.is_empty());
        assert_eq!(app.session.as_deref(), Some("crm-sync"));
    }

    #[test]
    fn a_finished_session_is_not_opened() {
        let jobs = sample_app().source.jobs();
        let mut own = session("shop-bot", Place::Central, None);
        let found = session_of(&jobs, std::slice::from_ref(&own), "shop-bot", 0);
        assert_eq!(found.as_deref(), Some("shop-bot"));
        own.state = SessionState::Done;
        assert_eq!(session_of(&jobs, &[own], "shop-bot", 0), None);
    }
}
