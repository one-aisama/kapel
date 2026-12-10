//! The State tab of the project card: sessions by state, token use by model and the project block (R-127).

use crate::app::App;
use crate::data::card::{MergeState, Section, TokenUse, WorkState};
use crate::data::processes::{Job, JobState};
use crate::data::sessions::{SessionInfo, SessionState};
use crate::draw::rows::{Align, Row, Table, blank, c, cs, head, info, kv, kv_styled};
use crate::draw::view::{View, bar};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;
use crate::tree::tree;

/// Width of a token bar in cells.
const BAR: u16 = 24;

/// How many sessions of the project are in each state, then the central session.
fn session_rows(sessions: &[SessionInfo], project: &str) -> Vec<Row> {
    let count = |state: SessionState| {
        let own = sessions.iter().filter(|s| s.project.as_deref() == Some(project));
        own.filter(|s| s.state == state).count()
    };
    let approval = count(SessionState::Approval);
    let style = if approval > 0 { theme::accent() } else { theme::bright() };
    let plain = |key: &str, state| kv(&t(key), count(state).to_string());
    let mut rows = vec![
        head(t("card.head_sessions")),
        plain("card.count_active", SessionState::Active),
        kv_styled(&t("card.count_approval"), approval.to_string(), style),
        plain("card.count_waiting", SessionState::Waiting),
        plain("card.count_done", SessionState::Done),
    ];
    if let Some(&(index, _)) = tree(sessions, project).first() {
        let central = &sessions[index];
        rows.push(kv(&t("card.central"), &central.name));
        rows.push(kv(&t("card.central_context"), central.context_label()));
    }
    rows
}

/// One line per model: its name, the bar of its share and the amount used.
fn token_rows(tokens: &[TokenUse]) -> Vec<Row> {
    let table = Table::new(&[], &[(BAR, Align::Left)], 16);
    let mut rows = vec![blank(), head(t("card.head_tokens"))];
    rows.extend(tokens.iter().map(|used| {
        let share = cs(bar(used.percent, 100, BAR.into()), theme::dim());
        info(vec![c(&used.model), share, cs(&used.amount, theme::bright())]).t(&table)
    }));
    rows
}

/// How many works of the sections and their sub-sections are in one of these states.
fn works_in(sections: &[Section], states: &[WorkState]) -> usize {
    let of = |s: &Section| {
        let own = s.works.iter().filter(|w| states.contains(&w.state)).count();
        own + works_in(&s.sections, states)
    };
    sections.iter().map(of).sum()
}

/// The numbers of waiting and blocked units of the merge queue, then each blocked unit.
fn queue_rows(merge: &MergeState) -> Vec<Row> {
    let blocked: Vec<_> = merge
        .waiting
        .iter()
        .filter_map(|u| u.blocked.as_ref().map(|reason| (&u.unit, reason)))
        .collect();
    let waiting = (merge.waiting.len() - blocked.len()).to_string();
    let count = blocked.len().to_string();
    let values = [("waiting", waiting.as_str()), ("blocked", count.as_str())];
    let mut rows = vec![kv(&t("card.merge_queue"), fill("card.merge_queue_value", &values))];
    rows.extend(blocked.into_iter().map(|(unit, reason)| kv(unit, reason)));
    rows
}

/// The main branch of the project, the works of its structure, its jobs, notes and merge queue.
fn project_rows(
    main_green: Option<bool>,
    merge: Option<&MergeState>,
    parts: &[Section],
    jobs: &[Job],
    notes: Option<u64>,
    project: &str,
) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("card.head_project"))];
    let red_head = merge.and_then(|m| m.red_head.as_deref());
    let main = match red_head {
        Some(head) => Some(fill("card.main_red_head", &[("head", head)])),
        None => main_green.map(|green| {
            t(if green {
                "projects.main_green"
            } else {
                "projects.main_red"
            })
        }),
    };
    if let Some(main) = main {
        rows.push(kv(&t("card.main_branch"), main));
    }
    let works = |states: &[WorkState]| works_in(parts, states).to_string();
    let held = [
        WorkState::Waiting,
        WorkState::Stuck,
        WorkState::WaitsAnswer,
        WorkState::WaitsRun,
    ];
    let (active, waiting) = (works(&[WorkState::Active]), works(&held));
    let values = [("active", active.as_str()), ("waiting", waiting.as_str())];
    rows.push(kv(&t("card.works"), fill("card.works_value", &values)));
    let count = |state: JobState| {
        let own = jobs.iter().filter(|j| j.project == project);
        own.filter(|j| j.state == state).count().to_string()
    };
    let (active, queued) = (count(JobState::Active), count(JobState::Queued));
    let failed = count(JobState::Failed);
    let values = [
        ("active", active.as_str()),
        ("queued", queued.as_str()),
        ("failed", failed.as_str()),
    ];
    rows.push(kv(&t("card.jobs"), fill("card.jobs_value", &values)));
    rows.extend(notes.map(|count| kv(&t("card.notes"), count.to_string())));
    rows.extend(merge.map(queue_rows).unwrap_or_default());
    rows
}

/// The tab.
pub struct State;

impl PageImpl for State {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        let mut rows = session_rows(&app.source.sessions(), name);
        let card = app.source.card_info(name);
        rows.extend(token_rows(&card.map(|i| i.tokens).unwrap_or_default()));
        let found = app.source.projects().into_iter().find(|p| p.name == *name);
        let main_green = found.and_then(|p| p.main_green);
        let parts = app.source.structure(name).parts;
        let merge = app.source.merge_state(name);
        let jobs = app.source.jobs();
        let notes = app.source.project_journal(name).map(|j| j.note_count);
        rows.extend(project_rows(main_green, merge.as_ref(), &parts, &jobs, notes, name));
        View {
            rows,
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::card::WaitingUnit;
    use crate::data::journal::ProjectJournal;
    use crate::shot::sample_app;
    use crate::source::Offline;

    fn rows_of(project: &str) -> Vec<Row> {
        let mut app = sample_app();
        app.project_page(project, 0);
        app.win().map(|w| State.view(&app, w)).unwrap_or_default().rows
    }

    fn texts(row: &Row) -> Vec<&str> {
        row.cells.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn the_sample_sessions_are_counted_by_state() {
        let rows = rows_of("shop-bot");
        let values: Vec<_> = rows[1..7].iter().map(|r| texts(r)[1]).collect();
        assert_eq!(values, ["6", "1", "0", "3", "shop-bot: general build", "84k / 200k"]);
        assert_eq!(texts(&rows[2])[0], t("card.count_approval"));
        assert_eq!(rows[2].cells[1].style, theme::accent());
        let calm = rows_of("crm-sync");
        assert_eq!(texts(&calm[2])[1], "0");
        assert_eq!(calm[2].cells[1].style, theme::bright());
    }

    #[test]
    fn the_sample_token_use_has_a_bar() {
        let rows = rows_of("shop-bot");
        assert_eq!(texts(&rows[8]), [t("card.head_tokens")]);
        let share = format!("{}{}", "█".repeat(10), "░".repeat(14));
        assert_eq!(texts(&rows[9]), ["opus", share.as_str(), "1300k"]);
    }

    #[test]
    fn the_project_block_follows_the_sample_structure_and_jobs() {
        for (project, main, works, jobs) in [
            ("shop-bot", "projects.main_green", ["3", "2"], ["3", "2", "1"]),
            ("crm-sync", "projects.main_green", ["1", "1"], ["1", "1", "0"]),
            ("kapel", "projects.main_red", ["1", "1"], ["0", "0", "0"]),
        ] {
            let rows = rows_of(project);
            let start = rows.iter().position(|r| texts(r) == [t("card.head_project")]);
            let block = &rows[start.unwrap()..];
            assert_eq!(block.len(), if project == "shop-bot" { 7 } else { 5 });
            assert_eq!(texts(&block[1]), [t("card.main_branch"), t(main)]);
            let values = [("active", works[0]), ("waiting", works[1])];
            let expected = fill("card.works_value", &values);
            assert_eq!(texts(&block[2]), [t("card.works"), expected]);
            let values = [("active", jobs[0]), ("queued", jobs[1]), ("failed", jobs[2])];
            let expected = fill("card.jobs_value", &values);
            assert_eq!(texts(&block[3]), [t("card.jobs"), expected]);
        }
    }

    #[test]
    fn stuck_and_held_works_are_counted_as_waiting() {
        let states = [WorkState::Stuck, WorkState::WaitsAnswer, WorkState::WaitsRun];
        let work = |state| crate::data::card::Work {
            id: "a".to_owned(),
            title: "a".to_owned(),
            state,
            note: None,
            wait: None,
        };
        let part = Section {
            works: states.map(work).to_vec(),
            ..Section::default()
        };
        let rows = project_rows(None, None, &[part], &[], None, "p");
        let values = [("active", "0"), ("waiting", "3")];
        assert_eq!(texts(&rows[2])[1], fill("card.works_value", &values));
    }

    #[test]
    fn the_sample_merge_queue_stands_below_the_jobs() {
        let rows = rows_of("shop-bot");
        let end = &rows[rows.len() - 2..];
        let values = [("waiting", "1"), ("blocked", "1")];
        let expected = fill("card.merge_queue_value", &values);
        assert_eq!(texts(&end[0]), [t("card.merge_queue"), expected]);
        assert_eq!(texts(&end[1]), ["U-15", "conflict with the main branch"]);
    }

    #[test]
    fn a_red_head_makes_the_main_branch_red() {
        let unit = WaitingUnit {
            unit: "U-1".to_owned(),
            blocked: None,
        };
        let mut merge = MergeState {
            red_head: Some("abc123".to_owned()),
            waiting: vec![unit],
            ..MergeState::default()
        };
        let red = fill("card.main_red_head", &[("head", "abc123")]);
        for main_green in [None, Some(true)] {
            let rows = project_rows(main_green, Some(&merge), &[], &[], None, "p");
            assert_eq!(texts(&rows[2]), [t("card.main_branch"), red.clone()]);
            assert_eq!(rows.len(), 6);
        }
        merge.red_head = None;
        let rows = project_rows(None, Some(&merge), &[], &[], None, "p");
        assert_eq!(texts(&rows[2])[0], t("card.works"));
        let values = [("waiting", "1"), ("blocked", "0")];
        assert_eq!(texts(&rows[4])[1], fill("card.merge_queue_value", &values));
        assert_eq!(project_rows(None, None, &[], &[], None, "p").len(), 4);
    }

    /// A source that gives nothing but a journal of three notes.
    struct Noted;

    impl crate::data::card::CardSource for Noted {
        fn project_journal(&self, _project: &str) -> Option<ProjectJournal> {
            Some(ProjectJournal {
                lines: Vec::new(),
                older: false,
                notes: Vec::new(),
                note_count: 3,
            })
        }
    }
    impl crate::data::sessions::SessionsSource for Noted {}
    impl crate::data::work::WorkSource for Noted {}
    impl crate::data::notices::NoticeSource for Noted {}
    impl crate::data::projects::ProjectsSource for Noted {}
    impl crate::data::newproject::NewProjectSource for Noted {}
    impl crate::data::processes::ProcessSource for Noted {}
    impl crate::data::devices::DeviceSource for Noted {}
    impl crate::data::harness::HarnessSource for Noted {}
    impl crate::data::systems::SystemsSource for Noted {}
    impl crate::data::norms::NormsSource for Noted {}
    impl crate::data::settings::SettingsSource for Noted {}

    #[test]
    fn the_number_of_notes_is_shown_when_the_source_has_a_journal() {
        let mut app = sample_app();
        app.project_page("shop-bot", 0);
        let notes_of = |app: &App| {
            let rows = app.win().map(|w| State.view(app, w)).unwrap_or_default().rows;
            let found = rows
                .iter()
                .find(|r| texts(r).first() == Some(&t("card.notes").as_str()));
            found.map(|r| texts(r)[1].to_owned())
        };
        app.source = Box::new(Noted);
        assert_eq!(notes_of(&app).as_deref(), Some("3"));
        app.source = Box::new(Offline);
        assert_eq!(notes_of(&app), None);
    }
}
