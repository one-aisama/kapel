//! The Sessions tab of the project card: the live tree of the project's sessions (R-126, R-127).

use crate::app::App;
use crate::data::sessions::{SessionInfo, SessionState};
use crate::draw::rows::{Align, Cell, Row, Table, c, cols, cs, head, item, text};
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

/// The heading, the column names and the live tree of the project.
fn live_rows(sessions: &[SessionInfo], project: &str) -> Vec<Row> {
    let keys = [
        "card.col_session",
        "card.col_connection",
        "card.col_context",
        "card.col_state",
    ];
    let names = keys.map(t);
    let columns = cols(&table(), &names.each_ref().map(String::as_str));
    let mut rows = vec![head(t("card.head_live")), columns];
    let live = tree(sessions, project);
    if live.is_empty() {
        rows.push(text(t("card.no_live")));
    }
    let shown = live.into_iter();
    rows.extend(shown.map(|(index, prefix)| row_of(&sessions[index], prefix)));
    rows
}

/// The tab.
pub struct Sessions;

impl PageImpl for Sessions {
    fn view(&self, app: &App, win: &Win) -> View {
        let Page::Project(name) = &win.page else {
            return View::default();
        };
        View {
            rows: live_rows(&app.source.sessions(), name),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::Place;
    use crate::data::sessions::tests::session;
    use crate::shot::sample_app;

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
}
