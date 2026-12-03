//! The system page: the parts of a system, its history and the sessions that work on it (R-120, R-122).

use crate::app::App;
use crate::data::sessions::{SessionInfo, SessionState};
use crate::data::systems::SystemInfo;
use crate::draw::rows::{Align, Row, Table, blank, c, cols, cs, head, info, item, kv, text, text_cells};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::t;
use crate::theme;

/// The names of the tabs, in their order.
const NAMES: [&str; 3] = ["systems.tab_parts", "systems.tab_history", "systems.tab_sessions"];

/// The description, the projects, every part with its lines and the security lines.
fn part_rows(system: &SystemInfo) -> Vec<Row> {
    let used = match system.used_by.as_slice() {
        [] => t("systems.used_none"),
        projects => projects.join(", "),
    };
    let description = text_cells(vec![c(&system.description)]);
    let mut rows = vec![description, blank(), kv(&t("systems.used_by"), used)];
    for (title, lines) in &system.parts {
        rows.extend([blank(), head(title)]);
        rows.extend(lines.iter().map(|line| info(vec![c(line)])));
    }
    rows.extend([blank(), text(t("systems.security_note"))]);
    if system.pending_security {
        let label = cs(t("systems.security_request"), theme::dim());
        let place = cs(t("systems.security_place"), theme::bright());
        rows.push(text_cells(vec![label, place]));
    }
    rows
}

/// One line per change: when and what.
fn history_rows(system: &SystemInfo) -> Vec<Row> {
    let table = Table::new(&[12], &[], 0);
    let mut rows = vec![head(t("systems.head_history"))];
    let line = |(when, what): &(String, String)| info(vec![cs(when, theme::dim()), c(what)]).t(&table);
    rows.extend(system.history.iter().map(line));
    rows
}

/// The sessions of the system that the source knows, in the order of the system.
fn sessions_of(app: &App, system: &SystemInfo) -> Vec<SessionInfo> {
    let all = app.source.sessions();
    let found = |id: &String| all.iter().find(|s| &s.id == id).cloned();
    system.sessions.iter().filter_map(found).collect()
}

/// The column names, then one selectable row per session: name, context and state.
fn session_rows(sessions: &[SessionInfo]) -> Vec<Row> {
    let table = Table::new(&[], &[(11, Align::Right)], 12);
    let names = ["systems.col_session", "systems.col_context", "systems.col_state"].map(t);
    let mut rows = vec![cols(&table, &names.each_ref().map(String::as_str))];
    rows.extend(sessions.iter().map(|session| {
        let style = match session.state {
            SessionState::Approval => theme::accent(),
            SessionState::Active => theme::bright(),
            SessionState::Waiting => theme::text(),
            SessionState::Done => theme::dim(),
        };
        let state = cs(session.state.label(), style);
        item(vec![c(&session.name), c(session.context_label()), state]).t(&table)
    }));
    if sessions.is_empty() {
        rows.push(text(t("systems.no_sessions")));
    }
    rows
}

/// The system the window names, as the source tells it now.
fn system_of(app: &App, win: &Win) -> Option<SystemInfo> {
    let Page::System(name) = &win.page else {
        return None;
    };
    app.source.systems().into_iter().find(|s| &s.name == name)
}

/// The page.
pub struct System;

impl PageImpl for System {
    fn crumb(&self, _app: &App, win: &Win, top: bool) -> String {
        let Page::System(name) = &win.page else {
            return String::new();
        };
        // The top window shows its tab in the tab row.
        if top {
            return name.clone();
        }
        format!("{name} › {}", t(NAMES[win.tab % NAMES.len()]))
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let tab = win.tab % NAMES.len();
        let rows = system_of(app, win).map(|system| match tab {
            0 => part_rows(&system),
            1 => history_rows(&system),
            _ => session_rows(&sessions_of(app, &system)),
        });
        let (select, open) = (t("systems.hint_select"), t("systems.hint_open"));
        let (tabs, back) = (t("systems.hint_tabs"), t("systems.hint_back"));
        let mut pairs = match tab {
            2 => vec![("↑↓", &*select), ("Enter", &*open)],
            _ => Vec::new(),
        };
        pairs.extend([("←→", &*tabs), ("Esc", &*back)]);
        View {
            tabs: NAMES.map(t).to_vec(),
            tab,
            rows: rows.unwrap_or_default(),
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        // Only the Sessions tab has anything to open.
        let on_sessions = win.tab % NAMES.len() == 2;
        let system = system_of(app, win).filter(|_| on_sessions);
        let sessions = system.map(|system| sessions_of(app, &system));
        if let Some(session) = sessions.unwrap_or_default().get(win.sel) {
            app.open_session(&session.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, sample_app};
    use ratatui::crossterm::event::KeyCode;

    fn page(name: &str) -> App {
        let mut app = sample_app();
        app.go(Page::Systems);
        app.open(Page::System(name.to_owned()));
        app
    }

    /// The cells of every row of the top window, joined.
    fn lines(app: &App) -> Vec<String> {
        let view = app.win().map(|w| System.view(app, w)).unwrap_or_default();
        let cells = |r: Row| r.cells.into_iter().map(|c| c.text).collect::<Vec<_>>();
        view.rows.into_iter().map(|r| cells(r).join("|")).collect()
    }

    #[test]
    fn the_three_tabs_of_a_sample_system() {
        let mut app = page("Standard build");
        let used = format!("{}|shop-bot, kapel", t("systems.used_by"));
        let request = [t("systems.security_request"), t("systems.security_place")].join("|");
        let parts = lines(&app);
        assert_eq!(parts[2..5], [used, String::new(), "Logic".to_owned()]);
        assert_eq!(parts.last(), Some(&request));
        press(&mut app, &[KeyCode::Right]);
        assert_eq!(lines(&app)[0], t("systems.head_history"));
        assert_eq!(lines(&app)[1], "yesterday|a hook before a merge added");
        press(&mut app, &[KeyCode::Right, KeyCode::Enter]);
        assert_eq!(lines(&app)[1], t("systems.no_sessions"));
        assert_eq!(app.title(), format!("{} › Standard build", t("systems.crumb")));
    }

    #[test]
    fn enter_opens_the_selected_session_of_a_system() {
        let mut app = page("Quick fixes");
        let security = t("systems.security_request");
        assert!(!lines(&app).iter().any(|l| l.starts_with(&security)));
        press(&mut app, &[KeyCode::Left]);
        let state = SessionState::Waiting.label();
        assert_eq!(lines(&app)[1], format!("\"Quick fixes\"|12k / 200k|{state}"));
        press(&mut app, &[KeyCode::Enter]);
        assert!(app.stack.is_empty());
        assert_eq!(app.session.as_deref(), Some("quick-fixes"));
    }
}
