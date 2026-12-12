//! The Jobs tab of the project card: active and queued jobs, then the journal of done and failed ones (R-127).

use crate::app::App;
use crate::data::processes::{Job, JobState};
use crate::data::sessions::{SessionInfo, SessionState};
use crate::draw::rows::{Align, Cell, Row, Table, blank, c, cols, cs, head, item, text};
use crate::draw::view::View;
use crate::pages::processes::{reason_row, run, state_text, state_width};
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

/// The done and failed jobs of the project, in journal order: the selectable rows after the live ones.
fn finished<'a>(jobs: &'a [Job], project: &str) -> Vec<&'a Job> {
    jobs.iter()
        .filter(|j| j.project == project && !j.state.live())
        .collect()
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

/// The live jobs, each with the lines under it, then the journal of done and failed ones.
fn job_rows(jobs: &[Job], project: &str, under: impl Fn(&Job) -> Vec<Row>) -> Vec<Row> {
    let table = table(state_width(jobs.iter().filter(|j| j.project == project)));
    let mut rows = Vec::from(heading("card.head_queue", &table));
    let running = live(jobs, project);
    if running.is_empty() {
        rows.push(text(t("card.no_jobs")));
    }
    for job in running {
        rows.push(item(cells(job)).t(&table));
        rows.extend(reason_row(job));
        rows.extend(under(job));
    }
    rows.push(blank());
    rows.extend(heading("card.head_job_journal", &table));
    let before = rows.len();
    rows.extend(finished(jobs, project).into_iter().map(|j| item(cells(j)).t(&table)));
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

/// The selected live job unless it is a merge: without a session it opens in place.
fn plain_job<'a>(jobs: &'a [Job], project: &str, sel: usize) -> Option<&'a Job> {
    live(jobs, project).get(sel).copied().filter(|j| !j.merge)
}

/// The selected journal job: only a selection past the live rows reaches the journal.
fn journal_job<'a>(jobs: &'a [Job], project: &str, sel: usize) -> Option<&'a Job> {
    let index = sel.checked_sub(live(jobs, project).len())?;
    finished(jobs, project).get(index).copied()
}

/// The tab.
pub struct Jobs;

impl PageImpl for Jobs {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        View {
            rows: job_rows(&app.source.jobs(), name, |job| run::under(app, win, job)),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Page::Project(name) = &win.page else {
            return;
        };
        let jobs = app.source.jobs();
        if let Some(id) = session_of(&jobs, &app.source.sessions(), name, win.sel) {
            app.open_session(&id);
        } else if let Some(job) = plain_job(&jobs, name, win.sel) {
            run::toggle(app, job);
        } else if let Some(job) = journal_job(&jobs, name, win.sel) {
            let (project, run) = (name.clone(), job.id.clone());
            app.open(Page::Run { project, run });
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
        let rows = job_rows(&jobs, "shop-bot", |_| Vec::new());
        assert_eq!(
            numbers(&rows, Kind::Item),
            ["206", "209", "210", "207", "208", "204", "203"]
        );
        let empty = job_rows(&jobs, "kapel", |_| Vec::new());
        assert_eq!(empty[2].cells[0].text, t("card.no_jobs"));
        assert_eq!(empty[6].cells[0].text, t("card.no_job_journal"));
    }

    #[test]
    fn a_waiting_job_of_the_tab_shows_why_it_waits() {
        let mut jobs = sample_app().source.jobs();
        jobs.retain(|j| j.id == "207");
        jobs[0].waits = Some("limiter busy".to_owned());
        let lines = drawn(&job_rows(&jobs, "shop-bot", |_| Vec::new()));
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
    fn enter_on_a_job_without_a_session_opens_it_in_place_and_closes_it_again() {
        let mut app = sample_app();
        app.project_page("shop-bot", 3);
        let view = |app: &App| app.win().map(|w| Jobs.view(app, w)).unwrap_or_default();
        let closed = drawn(&view(&app).rows);
        let selectable = view(&app).selectable();
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let open = drawn(&view(&app).rows);
        assert_eq!(open.len(), closed.len() + 6);
        assert!(app.win().is_some_and(|w| w.open.contains("shop-bot/209")));
        let at = closed.iter().position(|line| line.contains("return check"));
        let under = at.and_then(|at| open.get(at + 4));
        assert!(
            under.is_some_and(|line| line.contains("a paid order is returned")),
            "{open:?}"
        );
        assert_eq!(view(&app).selectable(), selectable);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(drawn(&view(&app).rows), closed);
        let jobs = app.source.jobs();
        let plain = |sel| plain_job(&jobs, "shop-bot", sel).map(|j| j.id.as_str());
        assert_eq!(plain(1), Some("209"));
        assert_eq!(plain(2), None, "a merge");
    }

    #[test]
    fn enter_on_a_finished_row_opens_its_run_page() {
        let mut app = sample_app();
        app.project_page("shop-bot", 3);
        let live = app
            .source
            .jobs()
            .iter()
            .filter(|j| j.project == "shop-bot" && j.state.live())
            .count();
        let downs = vec![KeyCode::Down; live + 1];
        press(&mut app, &downs);
        press(&mut app, &[KeyCode::Enter]);
        let top = app.win().map(|w| w.page.clone());
        let (project, run) = ("shop-bot".to_owned(), "203".to_owned());
        assert_eq!(top, Some(Page::Run { project, run }));
    }

    #[test]
    fn a_live_merge_row_without_a_session_is_not_a_journal_job() {
        let mut jobs = sample_app().source.jobs();
        jobs.retain(|j| j.project == "shop-bot");
        for job in jobs.iter_mut().filter(|j| j.merge) {
            job.session = None;
        }
        let live = live(&jobs, "shop-bot").len();
        let at = self::live(&jobs, "shop-bot").iter().position(|j| j.merge);
        let sel = at.unwrap_or(live);
        assert!(at.is_some());
        assert_eq!(session_of(&jobs, &[], "shop-bot", sel), None);
        assert!(plain_job(&jobs, "shop-bot", sel).is_none());
        assert!(journal_job(&jobs, "shop-bot", sel).is_none());
        assert_eq!(journal_job(&jobs, "shop-bot", live).map(|j| j.id.as_str()), Some("204"));
    }

    #[test]
    fn a_stub_journal_row_is_selectable_with_the_state_rightmost() {
        let mut jobs = sample_app().source.jobs();
        jobs.retain(|j| j.id == "204");
        let rows = job_rows(&jobs, "shop-bot", |_| Vec::new());
        let lines = drawn(&rows);
        assert_eq!(rows.iter().filter(|r| r.kind == Kind::Item).count(), 1);
        assert!(lines.iter().any(|l| l.ends_with(&JobState::Done.label())), "{lines:?}");
        assert_eq!(finished(&jobs, "shop-bot").len(), 1);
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
