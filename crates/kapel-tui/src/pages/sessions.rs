//! The sessions page: live sessions by project, system and outside ones, the journal, and a
//! peek that answers a question (R-124, R-126).

use crate::app::App;
use crate::data::sessions::{Place, SessionInfo, SessionState};
use crate::draw::rows::{Align, Cell, Row, Table, blank, c, cols, cs, head, item, keys, matches, text, text_cells};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;
use crate::tree::tree;

/// Project and context between the session name and the state.
fn table() -> Table {
    let mids = [(12, Align::Left), (11, Align::Right)];
    Table::new(&[], &mids, 13)
}

fn state_cell(state: SessionState) -> Cell {
    let style = match state {
        SessionState::Approval => theme::accent(),
        SessionState::Active => theme::bright(),
        SessionState::Waiting => theme::text(),
        SessionState::Done => theme::dim(),
    };
    cs(state.label(), style)
}

/// One session; a name without a tree prefix stands out.
fn row_of(session: &SessionInfo, prefix: String, project: String) -> Row {
    let name = if prefix.is_empty() {
        cs(&session.name, theme::bright())
    } else {
        c(&session.name)
    };
    let context = c(session.context_label());
    item(vec![name, c(project), context, state_cell(session.state)])
        .t(&table())
        .pre(prefix)
}

/// The column names; the third column differs between the live list and the journal.
fn columns(third: &str) -> Row {
    let keys = [
        "sessions.col_session",
        "sessions.col_project",
        third,
        "sessions.col_state",
    ];
    let names = keys.map(t);
    cols(&table(), &names.each_ref().map(String::as_str))
}

/// The trees of the projects in their order, the live system and outside sessions, then the
/// journal of finished ones; with them the session id of every selectable row, in order.
fn build(sessions: &[SessionInfo], projects: &[String], query: &str) -> (Vec<Row>, Vec<String>) {
    let found = |s: &SessionInfo| {
        let project = s.project.as_deref().unwrap_or_default();
        matches(query, &format!("{} {project}", s.name))
    };
    let mut rows = vec![head(t("sessions.head_projects")), columns("sessions.col_context")];
    let mut ids = Vec::new();
    for project in projects {
        for (index, prefix) in tree(sessions, project) {
            let session = &sessions[index];
            if found(session) {
                // Only the central session at the top of a tree names the project.
                let named = if prefix.is_empty() { project.as_str() } else { "" };
                rows.push(row_of(session, prefix, named.to_owned()));
                ids.push(session.id.clone());
            }
        }
    }
    if ids.is_empty() {
        rows.push(text(t("sessions.no_match")));
    }
    let groups = [
        (Place::System, "sessions.head_systems"),
        (Place::Outside, "sessions.head_outside"),
    ];
    for (place, title) in groups {
        let mut live = sessions
            .iter()
            .filter(|s| s.place == place && s.state != SessionState::Done && found(s))
            .peekable();
        if live.peek().is_none() {
            continue;
        }
        rows.extend([blank(), head(t(title))]);
        rows.extend(live.map(|s| {
            let project = match place {
                Place::System => t("sessions.system_project"),
                _ => s.project.clone().unwrap_or_default(),
            };
            ids.push(s.id.clone());
            row_of(s, String::new(), project)
        }));
    }
    rows.extend([blank(), head(t("sessions.head_journal")), columns("sessions.col_when")]);
    let before = ids.len();
    for s in sessions.iter().filter(|s| s.state == SessionState::Done && found(s)) {
        let project = c(s.project.clone().unwrap_or_default());
        let cells = vec![c(&s.name), project, c(&s.age), state_cell(s.state)];
        rows.push(item(cells).t(&table()));
        ids.push(s.id.clone());
    }
    if ids.len() == before {
        rows.push(text(t("sessions.no_finished")));
    }
    (rows, ids)
}

/// The page over the source of the app, filtered by the query of the window.
fn page_of(app: &App, win: &Win) -> (Vec<Row>, Vec<String>) {
    let projects: Vec<String> = app.source.projects().into_iter().map(|p| p.name).collect();
    build(&app.source.sessions(), &projects, &win.query)
}

/// The session under the cursor of the window.
fn selected(app: &App, win: &Win) -> Option<SessionInfo> {
    let id = page_of(app, win).1.into_iter().nth(win.sel)?;
    app.source.sessions().into_iter().find(|s| s.id == id)
}

/// The panel of a peek: who and where, the last answer, the question with its answer keys.
fn panel(app: &App, session: &SessionInfo) -> Vec<Row> {
    let peek = app.source.peek(&session.id);
    let place = format!("  ·  {}  ·  {}", session.connection, session.dir);
    let last = peek.last_answer.unwrap_or_else(|| "—".to_owned());
    let mut rows = vec![
        text_cells(vec![cs(&session.name, theme::bright()), cs(place, theme::dim())]),
        text_cells(vec![cs(t("sessions.last_answer"), theme::dim()), c(last)]),
    ];
    let Some(question) = peek.question else {
        rows.push(text(t("sessions.no_question")));
        return rows;
    };
    let label = cs(t("sessions.question"), theme::dim());
    rows.push(text_cells(vec![label, cs(question.text, theme::bright())]));
    let numbered = question.options.into_iter().enumerate();
    let answers: Vec<_> = numbered.map(|(k, word)| ((k + 1).to_string(), word)).collect();
    rows.push(keys(&answers));
    rows
}

/// Answers the question of the peeked session; `option` counts from 0.
fn answer(app: &mut App, session: &SessionInfo, option: usize) {
    let question = app.source.peek(&session.id).question;
    if question.is_none_or(|q| option >= q.options.len()) {
        return app.say(t("sessions.no_option"));
    }
    match app.source.answer(&session.id, option) {
        Ok(()) => app.say(fill("sessions.answered", &[("name", &session.name)])),
        Err(_) => app.say(t("sessions.refused")),
    }
}

/// The keys of the window, which differ while peeking.
fn page_hints(peek: bool) -> Vec<(String, String)> {
    if peek {
        return hints(&[
            ("1–9", &t("sessions.hint_answer")),
            ("Space", &t("sessions.hint_hide")),
            ("Enter", &t("sessions.hint_open")),
            ("Esc", &t("sessions.hint_back")),
        ]);
    }
    hints(&[
        ("↑↓", &t("sessions.hint_select")),
        ("Space", &t("sessions.hint_peek")),
        ("Enter", &t("sessions.hint_open")),
        ("/", &t("sessions.hint_search")),
        ("Esc", &t("sessions.hint_close")),
    ])
}

/// The page.
pub struct Sessions;

impl PageImpl for Sessions {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("sessions.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let peeked = selected(app, win).filter(|_| win.peek);
        View {
            search: true,
            rows: page_of(app, win).0,
            panel: peeked.map(|s| panel(app, &s)).unwrap_or_default(),
            hints: page_hints(win.peek),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if let Some(id) = page_of(app, win).1.get(win.sel) {
            app.open_session(id);
        }
    }

    /// Space shows or hides the peek; while it is shown, digits answer its question.
    fn action(&self, app: &mut App, win: &Win, key: char) {
        match key {
            ' ' => {
                if let Some(w) = app.win_mut() {
                    w.peek = !w.peek;
                }
            }
            '1'..='9' if win.peek => {
                if let Some(session) = selected(app, win) {
                    answer(app, &session, usize::from(key as u8 - b'1'));
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::tests::session;
    use crate::draw::rows::Kind;
    use crate::pages::Page;
    use crate::shot::{press, sample_app, typed};
    use ratatui::crossterm::event::KeyCode;

    /// Every section title, and every session row as prefix with name, project and context.
    fn lines(rows: &[Row]) -> Vec<String> {
        let shown = rows.iter().filter(|r| matches!(r.kind, Kind::Head | Kind::Item));
        shown
            .map(|r| {
                let cells: Vec<&str> = r.cells.iter().take(3).map(|c| c.text.as_str()).collect();
                format!("{}{}", r.pre, cells.join(" | "))
            })
            .collect()
    }

    #[test]
    fn live_sessions_are_grouped_by_project_then_system_and_outside() {
        let mut app = sample_app();
        app.go(Page::Sessions);
        assert_eq!(app.title(), t("sessions.crumb"));
        let view = app.win().map(|w| Sessions.view(&app, w)).unwrap_or_default();
        let system = format!("\"Quick fixes\" | {} | 12k / 200k", t("sessions.system_project"));
        let shown = lines(&view.rows);
        let journal = shown.iter().position(|l| *l == t("sessions.head_journal"));
        assert_eq!(
            shown[..journal.unwrap_or_default()],
            [
                t("sessions.head_projects"),
                "shop-bot: general build | shop-bot | 84k / 200k".to_owned(),
                "├─ Cart and payment |  | 61k / 200k".to_owned(),
                "│  ├─ Line: saving the cart |  | 23k / 200k".to_owned(),
                "│  └─ Line: restore after login |  | 31k / 200k".to_owned(),
                "└─ Warehouse |  | 47k / 200k".to_owned(),
                "   └─ Line: product return |  | 18k / 200k".to_owned(),
                "      └─ Return review |  | 9k / 200k".to_owned(),
                "crm-sync: general build | crm-sync | 40k / 200k".to_owned(),
                "kapel: general build | kapel | 52k / 200k".to_owned(),
                t("sessions.head_systems"),
                system,
                t("sessions.head_outside"),
                "terminal on desk-linux | kapel | 30k / 200k".to_owned(),
            ]
        );
        let states: Vec<_> = view.rows.iter().filter_map(|r| r.state()).collect();
        assert_eq!(states[0].text, t("sessions.col_state"));
        assert_eq!(states[1].text, SessionState::Approval.label());
    }

    #[test]
    fn finished_sessions_are_only_in_the_journal() {
        let mut sessions = vec![
            session("center", Place::Central, None),
            session("line", Place::Line, Some("center")),
            session("system", Place::System, None),
            session("outside", Place::Outside, None),
        ];
        for finished in &mut sessions[1..] {
            finished.state = SessionState::Done;
        }
        let (rows, ids) = build(&sessions, &["alpha".to_owned()], "");
        assert_eq!(
            lines(&rows),
            [
                t("sessions.head_projects"),
                "center | alpha | —".to_owned(),
                t("sessions.head_journal"),
                "line | alpha | ".to_owned(),
                "system | alpha | ".to_owned(),
                "outside | alpha | ".to_owned(),
            ]
        );
        assert_eq!(ids, ["center", "line", "system", "outside"]);
    }

    /// The texts of the page: the first cell of every row that has one.
    fn first_cells(app: &App) -> Vec<String> {
        let view = app.win().map(|w| Sessions.view(app, w)).unwrap_or_default();
        let cells = view.rows.iter().filter_map(|r| r.cells.first());
        cells.map(|c| c.text.clone()).collect()
    }

    #[test]
    fn search_filters_by_name_and_project_and_tells_what_is_empty() {
        let mut app = sample_app();
        app.go(Page::Sessions);
        press(&mut app, &[KeyCode::Char('/')]);
        typed(&mut app, "CRM-sync");
        let shown = first_cells(&app);
        assert!(shown.contains(&"crm-sync: general build".to_owned()));
        assert!(!shown.contains(&"kapel: general build".to_owned()));
        typed(&mut app, " nothing");
        let shown = first_cells(&app);
        for key in ["sessions.no_match", "sessions.no_finished"] {
            assert!(shown.contains(&t(key)), "{key}");
        }
    }

    #[test]
    fn enter_makes_the_selected_session_the_work_area() {
        let mut app = sample_app();
        app.go(Page::Sessions);
        press(&mut app, &[KeyCode::Char('/')]);
        typed(&mut app, "warehouse");
        let projects = ["shop-bot".to_owned()];
        let (_, ids) = build(&app.source.sessions(), &projects, "warehouse");
        press(&mut app, &[KeyCode::Enter, KeyCode::Enter]);
        assert!(app.stack.is_empty());
        assert_eq!(app.session.as_ref(), ids.first());
        assert_eq!(app.cur_session().map(|s| s.name), Some("Warehouse".to_owned()));
    }

    #[test]
    fn a_peek_answer_closes_the_question() {
        let mut app = sample_app();
        app.go(Page::Sessions);
        let view = |app: &App| app.win().map(|w| Sessions.view(app, w)).unwrap_or_default();
        assert!(view(&app).panel.is_empty());
        typed(&mut app, " ");
        let peeked = view(&app);
        assert_eq!(peeked.panel.len(), 4);
        assert_eq!(peeked.hints, page_hints(true));
        assert_ne!(peeked.hints, page_hints(false));
        typed(&mut app, "9");
        assert_eq!(app.toast, Some(t("sessions.no_option")));
        assert!(app.source.peek("shop-bot").question.is_some());
        typed(&mut app, "1");
        assert!(app.source.peek("shop-bot").question.is_none());
        let shown = view(&app).panel;
        assert_eq!(
            shown.last().map(|r| r.cells[0].text.clone()),
            Some(t("sessions.no_question"))
        );
        typed(&mut app, " ");
        assert!(view(&app).panel.is_empty());
    }
}
