//! The sessions page: live sessions grouped by project, then system and outside ones (R-126).

use crate::app::App;
use crate::data::sessions::{Place, SessionInfo, SessionState};
use crate::draw::rows::{Align, Cell, Row, Table, blank, c, cols, cs, head, item};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::t;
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

/// The trees of the projects in their order, then the live system and outside sessions.
fn rows(sessions: &[SessionInfo], projects: &[String]) -> Vec<Row> {
    let names = [
        t("sessions.col_session"),
        t("sessions.col_project"),
        t("sessions.col_context"),
        t("sessions.col_state"),
    ];
    let mut rows = vec![
        head(t("sessions.head_projects")),
        cols(&table(), &names.each_ref().map(String::as_str)),
    ];
    for project in projects {
        for (index, prefix) in tree(sessions, project) {
            // Only the central session at the top of a tree names the project.
            let named = if prefix.is_empty() { project.as_str() } else { "" };
            rows.push(row_of(&sessions[index], prefix, named.to_owned()));
        }
    }
    let groups = [
        (Place::System, "sessions.head_systems"),
        (Place::Outside, "sessions.head_outside"),
    ];
    for (place, title) in groups {
        let mut live = sessions
            .iter()
            .filter(|s| s.place == place && s.state != SessionState::Done)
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
            row_of(s, String::new(), project)
        }));
    }
    rows
}

/// The page.
pub struct Sessions;

impl PageImpl for Sessions {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("sessions.crumb")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        let projects: Vec<String> = app.source.projects().into_iter().map(|p| p.name).collect();
        View {
            rows: rows(&app.source.sessions(), &projects),
            hints: hints(&[("↑↓", &t("sessions.hint_select")), ("Esc", &t("sessions.hint_close"))]),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::tests::session;
    use crate::draw::rows::Kind;
    use crate::pages::Page;
    use crate::shot::sample_app;

    /// Every section title, and every session row as prefix with name, project and context.
    fn lines(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .filter_map(|r| match r.kind {
                Kind::Head => Some(format!("# {}", r.cells[0].text)),
                Kind::Item => {
                    let cells = &r.cells;
                    let (name, project) = (&cells[0].text, &cells[1].text);
                    Some(format!("{}{name} | {project} | {}", r.pre, cells[2].text))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn live_sessions_are_grouped_by_project_then_system_and_outside() {
        let mut app = sample_app();
        app.go(Page::Sessions);
        assert_eq!(app.title(), t("sessions.crumb"));
        let view = app.win().map(|w| Sessions.view(&app, w)).unwrap_or_default();
        let head = |key: &str| format!("# {}", t(key));
        let system = format!("\"Quick fixes\" | {} | 12k / 200k", t("sessions.system_project"));
        assert_eq!(
            lines(&view.rows),
            [
                head("sessions.head_projects"),
                "shop-bot: general build | shop-bot | 84k / 200k".to_owned(),
                "├─ Cart and payment |  | 61k / 200k".to_owned(),
                "│  ├─ Line: saving the cart |  | 23k / 200k".to_owned(),
                "│  └─ Line: restore after login |  | 31k / 200k".to_owned(),
                "└─ Warehouse |  | 47k / 200k".to_owned(),
                "   └─ Line: product return |  | 18k / 200k".to_owned(),
                "      └─ Return review |  | 9k / 200k".to_owned(),
                "crm-sync: general build | crm-sync | 40k / 200k".to_owned(),
                "kapel: general build | kapel | 52k / 200k".to_owned(),
                head("sessions.head_systems"),
                system,
                head("sessions.head_outside"),
                "terminal on desk-linux | kapel | 30k / 200k".to_owned(),
            ]
        );
        let states: Vec<_> = view.rows.iter().filter_map(|r| r.state()).collect();
        assert_eq!(states[0].text, t("sessions.col_state"));
        assert_eq!(states[1].text, SessionState::Approval.label());
    }

    #[test]
    fn no_finished_session_is_among_the_live_rows() {
        let mut sessions = vec![
            session("center", Place::Central, None),
            session("line", Place::Line, Some("center")),
            session("system", Place::System, None),
            session("outside", Place::Outside, None),
        ];
        for finished in &mut sessions[1..] {
            finished.state = SessionState::Done;
        }
        let shown = lines(&rows(&sessions, &["alpha".to_owned()]));
        let only = [
            format!("# {}", t("sessions.head_projects")),
            "center | alpha | —".to_owned(),
        ];
        assert_eq!(shown, only);
    }
}
