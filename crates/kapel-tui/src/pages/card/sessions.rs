//! The Sessions tab of the project card: the live tree of the project's sessions and the journal (R-126, R-127).

use crate::app::App;
use crate::data::sessions::{SessionInfo, SessionState};
use crate::draw::rows::{Align, Cell, Row, Table, blank, c, cols, cs, head, item, text};
use crate::draw::view::View;
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;
use crate::tree::tree;

/// Connection and context between the session name and the state.
fn table() -> Table {
    let mids = [(24, Align::Left), (11, Align::Right)];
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

/// One session; only the central one at the top of the tree stands out and shows its connection.
fn row_of(session: &SessionInfo, prefix: String) -> Row {
    let (name, connection) = if prefix.is_empty() {
        (cs(&session.name, theme::bright()), c(&session.connection))
    } else {
        (c(&session.name), c(""))
    };
    let context = c(session.context_label());
    item(vec![name, connection, context, state_cell(session.state)])
        .t(&table())
        .pre(prefix)
}

/// The column names; the third column differs between the live list and the journal.
fn columns(third: &str) -> Row {
    let keys = ["card.col_session", "card.col_connection", third, "card.col_state"];
    let names = keys.map(t);
    cols(&table(), &names.each_ref().map(String::as_str))
}

/// The heading, the column names and the live tree of the project.
fn live_rows(sessions: &[SessionInfo], project: &str) -> Vec<Row> {
    let mut rows = vec![head(t("card.head_live")), columns("card.col_context")];
    let live = tree(sessions, project);
    if live.is_empty() {
        rows.push(text(t("card.no_live")));
    }
    let shown = live.into_iter();
    rows.extend(shown.map(|(index, prefix)| row_of(&sessions[index], prefix)));
    rows
}

/// The finished sessions of the project, in the order of the source.
fn finished<'a>(sessions: &'a [SessionInfo], project: &str) -> impl Iterator<Item = &'a SessionInfo> {
    sessions
        .iter()
        .filter(move |s| s.state == SessionState::Done && s.project.as_deref() == Some(project))
}

/// The journal: every finished session with how it ended and when.
fn journal_rows(sessions: &[SessionInfo], project: &str) -> Vec<Row> {
    let mut rows = vec![blank(), head(t("card.head_journal")), columns("card.col_when")];
    let before = rows.len();
    rows.extend(finished(sessions, project).map(|s| {
        let name = match &s.ended {
            Some(ended) => format!("{} · {ended}", s.name),
            None => s.name.clone(),
        };
        let cells = vec![c(name), c(&s.connection), c(&s.age), state_cell(s.state)];
        item(cells).t(&table())
    }));
    if rows.len() == before {
        rows.push(text(t("card.no_finished")));
    }
    rows
}

/// The session ids of the selectable rows, in order: the live tree, then the journal.
fn ids(sessions: &[SessionInfo], project: &str) -> Vec<String> {
    let live = tree(sessions, project).into_iter().map(|(index, _)| &sessions[index]);
    live.chain(finished(sessions, project)).map(|s| s.id.clone()).collect()
}

/// The tab.
pub struct Sessions;

impl PageImpl for Sessions {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        let sessions = app.source.sessions();
        let mut rows = live_rows(&sessions, name);
        rows.extend(journal_rows(&sessions, name));
        View {
            rows,
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Page::Project(name) = &win.page else {
            return;
        };
        if let Some(id) = ids(&app.source.sessions(), name).get(win.sel) {
            app.open_session(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::Place;
    use crate::data::sessions::tests::session;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    /// A row as its tree prefix with its cells.
    fn line(row: &Row) -> String {
        let cells: Vec<&str> = row.cells.iter().map(|c| c.text.as_str()).collect();
        format!("{}{}", row.pre, cells.join(" | "))
    }

    #[test]
    fn the_sample_project_shows_its_live_tree() {
        let mut app = sample_app();
        app.project_page("shop-bot", 1);
        let view = app.win().map(|w| Sessions.view(&app, w)).unwrap_or_default();
        assert_eq!(line(&view.rows[0]), t("card.head_live"));
        let names: Vec<_> = view.rows[2..]
            .iter()
            .take_while(|r| !r.cells.is_empty())
            .map(|r| format!("{}{}", r.pre, r.cells[0].text))
            .collect();
        assert_eq!(
            names,
            [
                "shop-bot: general build",
                "├─ Cart and payment",
                "│  ├─ Line: saving the cart",
                "│  └─ Line: restore after login",
                "└─ Warehouse",
                "   └─ Line: product return",
                "      └─ Return review",
            ]
        );
    }

    #[test]
    fn rows_hold_no_role_words_and_only_the_central_one_a_connection() {
        let mut sessions = vec![
            session("a", Place::Central, None),
            session("b", Place::Sub, Some("a")),
            session("c", Place::Line, Some("b")),
            session("d", Place::Review, Some("a")),
        ];
        for s in &mut sessions {
            s.connection = "link".to_owned();
            s.context = Some((42, 200));
        }
        let rows = live_rows(&sessions, "alpha");
        let state = SessionState::Active.label();
        assert_eq!(
            rows[2..].iter().map(line).collect::<Vec<_>>(),
            [
                format!("a | link | 42k / 200k | {state}"),
                format!("├─ b |  | 42k / 200k | {state}"),
                format!("│  └─ c |  | 42k / 200k | {state}"),
                format!("└─ d |  | 42k / 200k | {state}"),
            ]
        );
    }

    #[test]
    fn a_project_without_live_sessions_says_so() {
        let rows = live_rows(&[], "alpha");
        assert_eq!(rows.last().map(line), Some(t("card.no_live")));
    }

    #[test]
    fn earlier_central_sessions_are_only_in_the_journal() {
        let mut old = session("old", Place::Central, None);
        old.state = SessionState::Done;
        old.connection = "link".to_owned();
        old.age = "3 days".to_owned();
        old.ended = Some("limit reached".to_owned());
        let sessions = [old, session("center", Place::Central, None)];
        let state = SessionState::Done.label();
        assert_eq!(live_rows(&sessions, "alpha").len(), 3);
        let journal = journal_rows(&sessions, "alpha");
        assert_eq!(
            journal[3..].iter().map(line).collect::<Vec<_>>(),
            [format!("old · limit reached | link | 3 days | {state}")]
        );
        assert_eq!(ids(&sessions, "alpha"), ["center", "old"]);
        let empty = journal_rows(&sessions, "beta");
        assert_eq!(empty.last().map(line), Some(t("card.no_finished")));
    }

    #[test]
    fn enter_makes_the_selected_session_the_work_area() {
        // The seven live rows of the sample project stand above its journal.
        for (steps, id) in [(1, "cart"), (7, "shop-bot-2")] {
            let mut app = sample_app();
            app.project_page("shop-bot", 1);
            press(&mut app, &vec![KeyCode::Down; steps]);
            press(&mut app, &[KeyCode::Enter]);
            assert!(app.stack.is_empty());
            assert_eq!(app.session.as_deref(), Some(id));
        }
    }
}
