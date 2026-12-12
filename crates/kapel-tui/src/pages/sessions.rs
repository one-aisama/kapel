//! The sessions page: live sessions by project, system and outside ones, the journal, a peek (R-124, R-126).

use crate::app::App;
use crate::data::Refusal;
use crate::data::sessions::{Place, SessionInfo, SessionState, known};
use crate::data::work::with_mark;
use crate::draw::rows::{Align, Cell, Row, Table, blank, c, cols, cs, head, item, keys, matches, text, text_cells};
use crate::draw::view::{View, hints};
use crate::draw::widgets::trunc;
use crate::pages::notices::{answer_rows, refused_why};
use crate::pages::{PageImpl, Win, new_session};
use crate::screen::conversation::folded;
use crate::text::{fill, t};
use crate::theme;
use crate::tree::tree;
use std::collections::HashSet;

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

/// The state cell of a journal row: how the session ended, cut to the state column; the
/// generic state when the source does not tell it.
fn ending_cell(session: &SessionInfo) -> Cell {
    let mut cell = state_cell(session.state);
    if let Some(ended) = session.ended.as_deref().filter(|text| !text.is_empty()) {
        cell.text = trunc(ended, usize::from(table().state));
    }
    cell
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

/// The project column of a session outside the project trees.
fn project_text(session: &SessionInfo) -> String {
    match session.place {
        Place::System => t("sessions.system_project"),
        _ => session.project.clone().unwrap_or_default(),
    }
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

/// The found sessions of a project's tree and every parent above them, in tree order.
fn found_sessions(sessions: &[SessionInfo], project: &str, found: impl Fn(&SessionInfo) -> bool) -> Vec<SessionInfo> {
    let mut parents = HashSet::new();
    let mut kept = Vec::new();
    // Children follow their parent in a tree, so from the end a match reaches all above it.
    for (index, _) in tree(sessions, project).into_iter().rev() {
        let session = &sessions[index];
        if found(session) || parents.contains(session.id.as_str()) {
            parents.extend(session.parent.as_deref());
            kept.push(session.clone());
        }
    }
    kept.reverse();
    kept
}

/// The trees of the projects in their order, the live system and outside sessions, then the
/// journal of finished ones; with them the session id of every selectable row, in order.
fn build(sessions: &[SessionInfo], projects: &[String], query: &str) -> (Vec<Row>, Vec<String>) {
    let found = |s: &SessionInfo| matches(query, &format!("{} {}", s.name, project_text(s)));
    let mut rows = vec![head(t("sessions.head_projects")), columns("sessions.col_context")];
    let mut ids = Vec::new();
    for project in projects {
        let shown = found_sessions(sessions, project, found);
        // The branches are drawn over the shown rows only, so the last of them closes its branch.
        for (index, prefix) in tree(&shown, project) {
            let session = &shown[index];
            // Only the central session at the top of a tree names the project.
            let named = if prefix.is_empty() { project.as_str() } else { "" };
            rows.push(row_of(session, prefix, named.to_owned()));
            ids.push(session.id.clone());
        }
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
            ids.push(s.id.clone());
            row_of(s, String::new(), project_text(s))
        }));
    }
    // Ids so far are those of every live row: the project trees, system and outside sessions.
    if ids.is_empty() && !query.is_empty() {
        rows.push(text(t("sessions.no_match")));
    }
    rows.extend([blank(), head(t("sessions.head_journal")), columns("sessions.col_when")]);
    let before = ids.len();
    for s in sessions.iter().filter(|s| s.state == SessionState::Done && found(s)) {
        let project = c(project_text(s));
        let cells = vec![c(&s.name), project, c(&s.age), ending_cell(s)];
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
    build(&app.source.all_sessions(), &projects, &win.query)
}

/// The session under the cursor of the window.
fn selected(app: &App, win: &Win) -> Option<SessionInfo> {
    let id = page_of(app, win).1.into_iter().nth(win.sel)?;
    app.source.all_sessions().into_iter().find(|s| s.id == id)
}

/// The panel of a peek: who and where, the last answer, the question with its answer keys.
fn panel(app: &App, session: &SessionInfo) -> Vec<Row> {
    let peek = app.source.peek(&session.id);
    let model = session.model_label();
    let given = known(&[
        &session.connection,
        &session.device,
        &session.dir,
        &model,
        &session.role,
        &session.permissions,
    ]);
    let apart = !session.name.is_empty() && !given.is_empty();
    let separator = if apart { "  ·  " } else { "" };
    let place = format!("{separator}{given}");
    let last = peek.last_answer.unwrap_or_else(|| "—".to_owned());
    let mut rows = vec![
        text_cells(vec![cs(&session.name, theme::bright()), cs(place, theme::dim())]),
        text_cells(vec![cs(t("sessions.last_answer"), theme::dim()), c(last)]),
    ];
    let Some(question) = peek.question else {
        rows.push(text(t("sessions.no_question")));
        return rows;
    };
    let label = t("sessions.question");
    let indent = " ".repeat(label.chars().count());
    let width = 58usize.saturating_sub(indent.len());
    for (k, line) in folded(&question.text, width).into_iter().enumerate() {
        let lead = if k == 0 { &label } else { &indent };
        rows.push(text_cells(vec![cs(lead, theme::dim()), cs(line, theme::bright())]));
    }
    let marked = question.marked.as_deref();
    let numbered = question.options.iter().enumerate();
    let answers: Vec<_> = numbered
        .map(|(k, word)| ((k + 1).to_string(), with_mark(marked, k, word)))
        .collect();
    rows.extend(answer_rows(&answers));
    if marked.is_some() {
        rows.push(keys(&[("s".to_owned(), t("common.send_marked"))]));
    }
    rows
}

/// Answers the question of the peeked session; `option` counts from 0.
fn answer(app: &mut App, session: &SessionInfo, option: usize) {
    let question = app.source.peek(&session.id).question;
    let Some(question) = question.filter(|q| option < q.options.len()) else {
        return app.say(t("sessions.no_option"));
    };
    let result = app.source.answer(&session.id, option);
    if question.marked.is_none() || result.is_err() {
        say_answer(app, &session.name, result);
    }
}

fn send_marked(app: &mut App, session: &SessionInfo) {
    let marked = app.source.peek(&session.id).question.and_then(|q| q.marked);
    match marked.map(|marked| marked.is_empty()) {
        Some(true) => app.say(t("common.need_mark")),
        Some(false) => {
            let result = app.source.send_marked(&session.id);
            say_answer(app, &session.name, result);
        }
        None => {}
    }
}

/// Says how the answer went: the reason of a refusal comes with the toast.
fn say_answer(app: &mut App, name: &str, result: Result<(), Refusal>) {
    match result {
        Ok(()) => app.say(fill("sessions.answered", &[("name", name)])),
        Err(refusal) => app.say(refused_why(&refusal, "sessions.refused_why")),
    }
}

/// Opens the New session panel for the project of the selected session, else of the current
/// one, else for the first project of the source.
fn start_new(app: &mut App, win: &Win) {
    let project = selected(app, win)
        .and_then(|s| s.project)
        .or_else(|| app.cur_session().and_then(|s| s.project))
        .or_else(|| app.source.projects().into_iter().next().map(|p| p.name));
    match project {
        Some(name) => new_session::open(app, &name),
        None => app.say(t("work.new_no_project")),
    }
}

/// The keys of the window, which differ while peeking.
fn page_hints(peek: bool, marking: bool) -> Vec<(String, String)> {
    if peek {
        let [answer, mark, send] = ["sessions.hint_answer", "common.hint_mark", "common.send_marked"].map(t);
        let mut pairs = if marking {
            vec![("1–9", &*mark), ("s", &*send)]
        } else {
            vec![("1–9", &*answer)]
        };
        let [hide, open, new, back] = [
            "sessions.hint_hide",
            "sessions.hint_open",
            "work.new_hint",
            "sessions.hint_back",
        ]
        .map(t);
        pairs.extend([("Space", &*hide), ("Enter", &*open), ("n", &*new), ("Esc", &*back)]);
        return hints(&pairs);
    }
    hints(&[
        ("↑↓", &t("sessions.hint_select")),
        ("Space", &t("sessions.hint_peek")),
        ("Enter", &t("sessions.hint_open")),
        ("n", &t("work.new_hint")),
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
        let asked = peeked.as_ref().and_then(|s| app.source.peek(&s.id).question);
        View {
            search: true,
            rows: page_of(app, win).0,
            panel: peeked.map(|s| panel(app, &s)).unwrap_or_default(),
            hints: page_hints(win.peek, asked.is_some_and(|q| q.marked.is_some())),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if let Some(id) = page_of(app, win).1.get(win.sel) {
            app.open_session(id);
        }
    }

    /// Space shows or hides the peek; while it is shown, digits answer or mark its question and s
    /// sends the marks. The key n opens the New session panel.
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
            's' if win.peek => {
                if let Some(session) = selected(app, win) {
                    send_marked(app, &session);
                }
            }
            'n' => start_new(app, win),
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
    use crate::sample::Sample;
    use crate::shot::{press, sample_app, typed};
    use crate::source::Offline;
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
                format!("system | {} | ", t("sessions.system_project")),
                "outside | alpha | ".to_owned(),
            ]
        );
        assert_eq!(ids, ["center", "line", "system", "outside"]);
    }

    #[test]
    fn the_journal_says_how_a_session_ended() {
        let long = "stopped by an unknown reason";
        let endings = [
            Some(t("sessions.ended_error")),
            Some(long.to_owned()),
            Some(String::new()),
            None,
        ];
        let sessions: Vec<_> = endings
            .into_iter()
            .enumerate()
            .map(|(number, ended)| {
                let mut finished = session(&number.to_string(), Place::Line, None);
                finished.state = SessionState::Done;
                finished.ended = ended;
                finished
            })
            .collect();
        let (rows, _) = build(&sessions, &[], "");
        let items = rows.iter().filter(|r| r.kind == Kind::Item);
        let states: Vec<_> = items.filter_map(|r| r.state().map(|c| c.text.clone())).collect();
        let done = SessionState::Done.label();
        let cut = trunc(long, usize::from(table().state));
        assert_ne!(cut, long);
        assert_eq!(states, [t("sessions.ended_error"), cut, done.clone(), done]);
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
    fn search_matches_the_shown_label_of_a_session_of_no_project() {
        let sessions = [session("system", Place::System, None)];
        let label = t("sessions.system_project");
        let (rows, ids) = build(&sessions, &[], &label);
        assert_eq!(ids, ["system"]);
        assert!(rows.iter().any(|r| r.cells.get(1).is_some_and(|c| c.text == label)));
    }

    #[test]
    fn nothing_found_is_told_only_for_a_search_without_any_live_row() {
        let sessions = [
            session("system", Place::System, None),
            session("outside", Place::Outside, None),
        ];
        let told = |sessions: &[SessionInfo], query: &str| {
            let (rows, _) = build(sessions, &["alpha".to_owned()], query);
            let nothing = t("sessions.no_match");
            rows.iter().any(|r| r.cells.first().is_some_and(|c| c.text == nothing))
        };
        assert!(!told(&sessions, "system"));
        assert!(!told(&sessions, "outside"));
        assert!(told(&sessions, "absent"));
        assert!(!told(&sessions, ""));
        assert!(!told(&[], ""));
    }

    #[test]
    fn search_keeps_the_parents_of_a_matching_child() {
        let sessions = [
            session("center", Place::Central, None),
            session("sub", Place::Sub, Some("center")),
            session("needle", Place::Line, Some("sub")),
            session("other", Place::Sub, Some("center")),
        ];
        let (rows, ids) = build(&sessions, &["alpha".to_owned()], "needle");
        assert_eq!(ids, ["center", "sub", "needle"]);
        assert_eq!(
            lines(&rows)[1..4],
            ["center | alpha | —", "└─ sub |  | —", "   └─ needle |  | —",]
        );
    }

    #[test]
    fn search_draws_the_branches_of_the_shown_rows() {
        let sessions = [
            session("center", Place::Central, None),
            session("sub", Place::Sub, Some("center")),
            session("needle-a", Place::Line, Some("sub")),
            session("hidden", Place::Line, Some("sub")),
            session("later", Place::Sub, Some("center")),
        ];
        let (rows, ids) = build(&sessions, &["alpha".to_owned()], "needle");
        assert_eq!(ids, ["center", "sub", "needle-a"]);
        assert_eq!(
            lines(&rows)[1..4],
            ["center | alpha | —", "└─ sub |  | —", "   └─ needle-a |  | —",]
        );
    }

    #[test]
    fn enter_makes_the_selected_session_the_work_area() {
        let mut app = sample_app();
        app.go(Page::Sessions);
        press(&mut app, &[KeyCode::Char('/')]);
        typed(&mut app, "warehouse");
        let projects = ["shop-bot".to_owned()];
        let (_, ids) = build(&app.source.sessions(), &projects, "warehouse");
        // The first row is the parent that the search keeps above the match.
        press(&mut app, &[KeyCode::Enter, KeyCode::Down, KeyCode::Enter]);
        assert!(app.stack.is_empty());
        assert_eq!(app.session.as_ref(), ids.get(1));
        assert_eq!(app.cur_session().map(|s| s.name), Some("Warehouse".to_owned()));
    }

    #[test]
    fn n_opens_the_new_session_panel_for_the_project_of_the_selected_row() {
        for keys in ["n", " n"] {
            let mut app = sample_app();
            app.go(Page::Sessions);
            // The eighth row is of another project than the current session.
            press(&mut app, &[KeyCode::Down; 7]);
            typed(&mut app, keys);
            assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewSession));
            assert_eq!(app.pages.new_session.draft.project, "crm-sync");
        }
    }

    /// Presses n on the Sessions page with the cursor on the system session, whose row gives no
    /// project.
    fn n_on_the_system_row(app: &mut App) {
        app.go(Page::Sessions);
        press(app, &[KeyCode::Down; 9]);
        let row = app.win().and_then(|w| selected(app, w));
        assert_eq!(row.map(|s| (s.place, s.project)), Some((Place::System, None)));
        typed(app, "n");
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewSession));
    }

    #[test]
    fn n_takes_the_project_of_the_current_session_when_the_row_gives_none() {
        let mut app = sample_app();
        app.open_session("crm-sync");
        // The first project of the source is another one.
        let first = app.source.projects().into_iter().next().map(|p| p.name);
        assert_ne!(first.as_deref(), Some("crm-sync"));
        n_on_the_system_row(&mut app);
        assert_eq!(app.pages.new_session.draft.project, "crm-sync");
    }

    #[test]
    fn n_takes_the_first_project_of_the_source_without_a_current_session() {
        let mut app = App::new(Box::new(Sample::default()));
        assert!(app.cur_session().is_none());
        let first = app.source.projects().into_iter().next().map(|p| p.name);
        n_on_the_system_row(&mut app);
        assert_eq!(Some(app.pages.new_session.draft.project.clone()), first);
    }

    #[test]
    fn n_without_any_project_says_so_and_opens_no_panel() {
        let mut app = App::new(Box::new(Offline));
        app.go(Page::Sessions);
        typed(&mut app, "n");
        assert_eq!(app.toast, Some(t("work.new_no_project")));
        assert_eq!(app.stack.len(), 1);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Sessions));
    }

    #[test]
    fn a_refused_answer_says_why() {
        let mut app = sample_app();
        say_answer(&mut app, "a", Err(Refusal::Said("the session is busy".to_owned())));
        assert_eq!(
            app.toast,
            Some(fill("sessions.refused_why", &[("reason", "the session is busy")]))
        );
        say_answer(&mut app, "a", Err(Refusal::Unavailable));
        let why = t("notices.why_unavailable");
        assert_eq!(app.toast, Some(fill("sessions.refused_why", &[("reason", &why)])));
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
        let given = "desk-linux  ·  ~/work/shop-bot  ·  opus (high)  ·  center  ·  default";
        assert!(peeked.panel[0].cells[1].text.ends_with(given));
        assert_eq!(peeked.hints, page_hints(true, false));
        assert_ne!(peeked.hints, page_hints(false, false));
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

    #[test]
    fn the_peek_separates_only_known_values() {
        let app = sample_app();
        let head = |s: &SessionInfo| {
            let cells = &panel(&app, s)[0].cells;
            cells.iter().map(|c| c.text.as_str()).collect::<String>()
        };
        let mut outside = session("probe", Place::Outside, None);
        outside.device = String::new();
        assert_eq!(head(&outside), "probe");
        outside.role = "center".to_owned();
        assert_eq!(head(&outside), "probe  ·  center");
        outside.name = String::new();
        assert_eq!(head(&outside), "center");
    }
}
