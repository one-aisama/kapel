//! The session picker: live sessions by project tree, then system and outside ones (R-123).

use crate::app::App;
use crate::data::sessions::{Place, SessionInfo, SessionState};
use crate::draw::rows::{Align, Row, Table, c, cols, cs, head, item};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::t;
use crate::theme;
use crate::tree::tree;

/// The place of a session between its name and its state.
fn table() -> Table {
    Table::new(&[], &[(34, Align::Left)], 13)
}

/// One session: name, device with folder, state; a name without a tree prefix stands out.
fn row_of(session: &SessionInfo, prefix: String) -> Row {
    let name = if prefix.is_empty() {
        cs(&session.name, theme::bright())
    } else {
        c(&session.name)
    };
    let place = c(format!("{} {}", session.device, session.dir));
    let style = match session.state {
        SessionState::Approval => theme::accent(),
        SessionState::Active => theme::bright(),
        SessionState::Waiting => theme::text(),
        SessionState::Done => theme::dim(),
    };
    let state = cs(session.state.label(), style);
    item(vec![name, place, state]).t(&table()).pre(prefix)
}

/// The rows of the picker and the session id of every selectable row, in order.
fn build(sessions: &[SessionInfo], projects: &[String]) -> (Vec<Row>, Vec<String>) {
    let names = ["sessions.col_session", "sessions.col_place", "sessions.col_state"].map(t);
    let mut rows = vec![cols(&table(), &names.each_ref().map(String::as_str))];
    let mut ids = Vec::new();
    for project in projects {
        let live = tree(sessions, project);
        if live.is_empty() {
            continue;
        }
        rows.push(head(project));
        for (index, prefix) in live {
            rows.push(row_of(&sessions[index], prefix));
            ids.push(sessions[index].id.clone());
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
        rows.push(head(t(title)));
        for session in live {
            rows.push(row_of(session, String::new()));
            ids.push(session.id.clone());
        }
    }
    (rows, ids)
}

/// The picker over the source of the app.
fn page_of(app: &App) -> (Vec<Row>, Vec<String>) {
    let projects: Vec<String> = app.source.projects().into_iter().map(|p| p.name).collect();
    build(&app.source.all_sessions(), &projects)
}

/// The position of the current session among the selectable rows; the first one when it has no row.
pub fn position(app: &App) -> usize {
    let ids = page_of(app).1;
    let at = ids.iter().position(|id| Some(id) == app.session.as_ref());
    at.unwrap_or(0)
}

/// The page.
pub struct Switch;

impl PageImpl for Switch {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("sessions.switch_crumb")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        let pairs = [
            ("↑↓", &*t("sessions.hint_select")),
            ("Enter", &*t("sessions.hint_open_work")),
            ("Esc", &*t("sessions.hint_close")),
        ];
        View {
            rows: page_of(app).0,
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        if let Some(id) = page_of(app).1.get(win.sel) {
            app.open_session(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::Kind;
    use crate::shot::{ctrl, press, render_text, sample_app};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn sessions_are_grouped_by_project_tree_then_system_and_outside() {
        let mut app = sample_app();
        ctrl(&mut app, 's');
        assert_eq!(app.title(), t("sessions.switch_crumb"));
        let view = app.win().map(|w| Switch.view(&app, w)).unwrap_or_default();
        let shown: Vec<String> = view
            .rows
            .iter()
            .map(|r| match r.kind {
                Kind::Item => format!("{}{} @ {}", r.pre, r.cells[0].text, r.cells[1].text),
                _ => r.cells[0].text.clone(),
            })
            .collect();
        assert_eq!(
            shown,
            [
                t("sessions.col_session"),
                "shop-bot".to_owned(),
                "shop-bot: general build @ desk-linux ~/work/shop-bot".to_owned(),
                "├─ Cart and payment @ desk-linux ~/work/shop-bot".to_owned(),
                "│  ├─ Line: saving the cart @ desk-linux ~/wt/save-cart".to_owned(),
                "│  └─ Line: restore after login @ desk-linux ~/wt/restore".to_owned(),
                "└─ Warehouse @ desk-linux ~/work/shop-bot".to_owned(),
                "   └─ Line: product return @ console-linux ~/wt/returns".to_owned(),
                "      └─ Return review @ console-linux ~/wt/returns".to_owned(),
                "crm-sync".to_owned(),
                "crm-sync: general build @ console-linux ~/work/crm-sync".to_owned(),
                "kapel".to_owned(),
                "kapel: general build @ desk-linux ~/work/kapel".to_owned(),
                t("sessions.head_systems"),
                "\"Quick fixes\" @ desk-linux ~/.kapel/quick-fixes".to_owned(),
                t("sessions.head_outside"),
                "terminal on desk-linux @ desk-linux ~/work/kapel".to_owned(),
            ]
        );
        let states: Vec<_> = view.rows.iter().filter_map(|r| r.state()).collect();
        assert_eq!(states[0].text, t("sessions.col_state"));
        assert_eq!(states[1].text, SessionState::Approval.label());
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert!(app.stack.is_empty());
        assert_eq!(app.session.as_deref(), Some("cart"));
    }

    #[test]
    fn the_picker_opens_on_the_current_session_and_enter_changes_the_place() {
        let mut app = sample_app();
        app.open_session("cart");
        ctrl(&mut app, 's');
        assert_eq!(app.win().map(|w| w.sel), Some(1));
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Enter]);
        assert!(app.stack.is_empty());
        assert_eq!(app.session.as_deref(), Some("restore"));
        let text = render_text(&mut app, 160, 48);
        let top = text.lines().find(|l| !l.is_empty()).unwrap_or_default();
        assert!(top.contains("desk-linux ~/wt/restore"), "{top}");
    }
}
