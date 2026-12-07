//! The system page: parts, history and sessions of a system; its change, copy and archive (R-120, R-122).

use crate::app::{App, Edit, EditKind};
use crate::data::Refusal;
use crate::data::sessions::{SessionInfo, SessionState};
use crate::data::systems::SystemInfo;
use crate::draw::rows::{Align, Row, Table, blank, c, cols, cs, head, info, item, kv, text, text_cells};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The names of the tabs, in their order.
const NAMES: [&str; 3] = ["systems.tab_parts", "systems.tab_history", "systems.tab_sessions"];

/// What the system does at the usage threshold: the newest change that says it, else `stop`.
fn usage_now(system: &SystemInfo) -> &str {
    let said = system
        .history
        .iter()
        .find_map(|(_, what)| what.strip_prefix("at the usage threshold: "));
    said.unwrap_or("stop")
}

/// The description, the projects, every part with its lines and the security lines.
fn part_rows(system: &SystemInfo) -> Vec<Row> {
    let used = match system.used_by.as_slice() {
        [] => t("systems.used_none"),
        projects => projects.join(", "),
    };
    let description = text_cells(vec![c(&system.description)]);
    let mut rows = vec![description, blank(), kv(&t("systems.used_by"), used)];
    rows.push(kv(&t("systems.usage_now"), usage_now(system).to_owned()));
    let table = Table::new(&[16], &[], 32);
    for (title, items) in &system.parts {
        rows.extend([blank(), head(title)]);
        rows.extend(items.iter().map(|element| {
            let id = cs(&element.id, theme::dim());
            let location = cs(&element.location, theme::dim());
            info(vec![id, c(&element.description), location]).t(&table)
        }));
    }
    rows.extend([blank(), text(t("systems.security_note"))]);
    if system.pending_security {
        let label = cs(t("systems.security_request"), theme::dim());
        let place = cs(t("systems.security_place"), theme::bright());
        rows.push(text_cells(vec![label, place]));
    }
    rows
}

/// One line per change: when and what; then the package history.
fn history_rows(system: &SystemInfo) -> Vec<Row> {
    let table = Table::new(&[12], &[], 0);
    let mut rows = vec![head(t("systems.head_history"))];
    let line = |(when, what): &(String, String)| info(vec![cs(when, theme::dim()), c(what)]).t(&table);
    rows.extend(system.history.iter().map(line));
    let table = Table::new(&[8, 16, 32], &[], 0);
    let names = [
        "systems.col_version",
        "systems.col_session",
        "systems.col_location",
        "systems.col_description",
    ]
    .map(t);
    rows.extend([blank(), head(t("systems.head_packages"))]);
    rows.push(cols(&table, &names.each_ref().map(String::as_str)));
    rows.extend(system.packages.iter().map(|package| {
        let version = c(package.version.to_string());
        let (session, location) = (c(&package.session), c(&package.location));
        info(vec![version, session, location, c(&package.description)]).t(&table)
    }));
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

/// Starts a session that changes the system and makes it the work area.
fn change(app: &mut App, name: &str) {
    match app.source.start_system_session(Some(name)) {
        Ok(id) => app.open_session(&id),
        Err(_) => app.say(t("systems.start_refused")),
    }
}

/// Makes a copy of the system; the page stays.
fn copy(app: &mut App, name: &str) {
    match app.source.copy_system(name) {
        Ok(()) => app.say(t("systems.copied")),
        Err(_) => app.say(t("systems.copy_refused")),
    }
}

/// The refusal to archive a system that these projects are built by.
fn used_refusal(projects: &[String]) -> String {
    fill("systems.archive_used", &[("projects", &projects.join(", "))])
}

/// Archives an unused system on the second press and leaves its page.
fn archive(app: &mut App, system: &SystemInfo) {
    // A used system is refused at once, without asking for the second press.
    if !system.used_by.is_empty() {
        app.say(used_refusal(&system.used_by));
        return;
    }
    if !app.dangerous("systems.confirm_archive") {
        return;
    }
    match app.source.archive_system(&system.name) {
        Ok(()) => {
            app.back();
            app.say(t("systems.archived"));
        }
        Err(Refusal::UsedBy(projects)) => app.say(used_refusal(&projects)),
        Err(_) => app.say(t("systems.archive_refused")),
    }
}

/// The roles whose model the owner can change.
const ROLES: [&str; 5] = ["center", "sub_center", "executor", "reviewer", "runner"];

/// Starts an empty text entry under the label with this key.
fn ask(app: &mut App, kind: EditKind, label: &str) {
    let label = label.to_owned();
    app.edit = Some(Edit {
        kind,
        label,
        text: String::new(),
    });
}

/// Sets the model of a role from the text "role model" and says the result.
fn set_model(app: &mut App, system: &str, text: &str) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let [role, model] = words[..] else {
        app.say(t("systems.model_words"));
        return;
    };
    if !ROLES.contains(&role) {
        app.say(t("systems.model_role"));
        return;
    }
    match app.source.set_role_model(system, role, model, "owner") {
        Ok(()) => app.say(t("systems.model_set")),
        Err(_) => app.say(t("systems.model_refused")),
    }
}

/// Sets the usage action from the text and says the result.
fn set_action(app: &mut App, system: &str, text: &str) {
    let action = text.trim();
    if !["stop", "hand_over"].contains(&action) {
        app.say(t("systems.action_invalid"));
        return;
    }
    match app.source.set_usage_action(system, action) {
        Ok(()) => app.say(t("systems.action_set")),
        Err(_) => app.say(t("systems.action_refused")),
    }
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
        let (change, copy) = (t("systems.hint_change"), t("systems.hint_copy"));
        let archive = t("systems.hint_archive");
        let (model, usage) = (t("systems.hint_model"), t("systems.hint_usage"));
        pairs.extend([("e", &*change), ("k", &*copy), ("a", &*archive)]);
        pairs.extend([("m", &*model), ("u", &*usage)]);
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

    fn action(&self, app: &mut App, win: &Win, key: char) {
        let Some(system) = system_of(app, win) else {
            return;
        };
        match key {
            'e' => change(app, &system.name),
            'k' => copy(app, &system.name),
            'a' => archive(app, &system),
            'm' => ask(app, EditKind::RoleModel, "systems.model_entry"),
            'u' => ask(app, EditKind::UsageAction, "systems.action_entry"),
            _ => {}
        }
    }

    fn commit_edit(&self, app: &mut App, win: &Win, kind: EditKind, text: &str) {
        let Some(system) = system_of(app, win) else {
            return;
        };
        match kind {
            EditKind::RoleModel => set_model(app, &system.name, text),
            EditKind::UsageAction => set_action(app, &system.name, text),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::sessions::Place;
    use crate::shot::{press, render_text, sample_app};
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
        let usage = format!("{}|stop", t("systems.usage_now"));
        assert_eq!(parts[2..6], [used, usage, String::new(), "Logic".to_owned()]);
        assert_eq!(parts.last(), Some(&request));
        let element = "logic-1|a structure item is split into tasks|parts/logic-1";
        assert_eq!(parts[6], element);
        press(&mut app, &[KeyCode::Right]);
        assert_eq!(lines(&app)[0], t("systems.head_history"));
        assert_eq!(lines(&app)[1], "yesterday|a hook before a merge added");
        let history = lines(&app);
        assert_eq!(history[5], t("systems.head_packages"));
        let newest = "2|build-change|packages/2|a hook before a merge added";
        let oldest = "1|build-start|packages/1|the first package";
        assert_eq!(history[7..], [newest, oldest]);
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

    #[test]
    fn archive_is_refused_while_used() {
        let mut app = page("Standard build");
        press(&mut app, &[KeyCode::Char('a')]);
        assert_eq!(
            app.toast,
            Some(used_refusal(&["shop-bot".to_owned(), "kapel".to_owned()]))
        );
        assert_eq!(app.confirm, None);
        press(&mut app, &[KeyCode::Char('a')]);
        assert!(!app.source.systems()[0].archived);
    }

    #[test]
    fn an_unused_system_is_archived_on_the_second_press() {
        let mut app = page("Quick fixes");
        assert_eq!(app.source.archive_project("crm-sync"), Ok(()));
        press(&mut app, &[KeyCode::Char('a')]);
        assert_eq!(app.confirm, Some(t("systems.confirm_archive")));
        assert!(!app.source.systems()[1].archived);
        press(&mut app, &[KeyCode::Char('a')]);
        assert!(app.source.systems()[1].archived);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Systems));
    }

    #[test]
    fn a_copy_appears_in_the_list() {
        let mut app = page("Quick fixes");
        press(&mut app, &[KeyCode::Char('k')]);
        assert_eq!(app.toast, Some(t("systems.copied")));
        press(&mut app, &[KeyCode::Esc]);
        assert!(render_text(&mut app, 160, 48).contains("Quick fixes (copy)"));
    }

    #[test]
    fn the_change_key_starts_a_session_and_opens_it() {
        let mut app = page("Quick fixes");
        press(&mut app, &[KeyCode::Char('e')]);
        assert!(app.stack.is_empty());
        assert_eq!(app.cur_session().map(|s| s.place), Some(Place::System));
    }

    /// Types the text into the open entry and commits it.
    fn enter_text(app: &mut App, key: char, text: &str) {
        press(app, &[KeyCode::Char(key)]);
        for ch in text.chars() {
            press(app, &[KeyCode::Char(ch)]);
        }
        press(app, &[KeyCode::Enter]);
    }

    fn usage_line(app: &App) -> String {
        lines(app)[3].clone()
    }

    #[test]
    fn the_model_and_action_keys_change_the_history() {
        let mut app = page("Quick fixes");
        enter_text(&mut app, 'm', "reviewer fast-model");
        assert_eq!(app.toast, Some(t("systems.model_set")));
        assert_eq!(usage_line(&app), format!("{}|stop", t("systems.usage_now")));
        enter_text(&mut app, 'u', "hand_over");
        assert_eq!(app.toast, Some(t("systems.action_set")));
        assert_eq!(usage_line(&app), format!("{}|hand_over", t("systems.usage_now")));
        press(&mut app, &[KeyCode::Right]);
        let history = lines(&app);
        assert_eq!(history[1], "now|at the usage threshold: hand_over");
        assert_eq!(history[2], "now|the model of reviewer set to fast-model: owner");
    }

    #[test]
    fn invalid_entries_send_nothing() {
        let mut app = page("Quick fixes");
        let before = app.source.systems()[1].history.len();
        for (key, text, said) in [
            ('m', "reviewer", "systems.model_words"),
            ('m', "boss fast-model", "systems.model_role"),
            ('u', "explode", "systems.action_invalid"),
        ] {
            enter_text(&mut app, key, text);
            assert_eq!(app.toast, Some(t(said)));
        }
        assert_eq!(app.source.systems()[1].history.len(), before);
    }
}
