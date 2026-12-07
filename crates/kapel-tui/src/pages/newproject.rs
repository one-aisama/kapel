//! The new project form: the draft of its steps and their view (R-142).

use crate::app::App;
use crate::data::Refusal;
use crate::data::card::LinkState;
use crate::data::harness::HarnessLink;
use crate::data::newproject::NewProject;
use crate::draw::rows::{Cell, Row, Table, blank, c, cs, info, item, text};
use crate::draw::view::{View, hints};
use crate::pages::{FolderTarget, Page, PageImpl, Win};
use crate::source::Source;
use crate::text::{fill, t};
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The folder the folders of new projects are proposed in.
const WORK_FOLDER: &str = "~/work";
/// The name of a project created without one.
const UNNAMED: &str = "new-project";
/// This device: the core itself makes the missing folder of a creation it accepts, and a new
/// connection is recorded on it when the link lists it in use.
pub(crate) const LOCAL_DEVICE: &str = "local";
/// The end of the core's words before the cause of a creation session that did not start.
const NOT_STARTED: &str = "did not start: ";
/// The positions of the typed steps, which show a cursor when selected.
const NAME: usize = 0;
const FOLDER: usize = 3;
/// The positions of the steps changed with the left and right arrows; the system is the last step.
pub(super) const PRIMARY: usize = 1;
pub(super) const DEVICE: usize = 2;
/// The positions of the extras, picked with the right arrow and removed with Backspace.
const CONNECTIONS: usize = 4;
const DEVICES: usize = 5;
pub(super) const SYSTEM: usize = 6;
/// The optional typed step after the system, only of a new project.
const IDEA: usize = 7;

/// The draft of a new project while its steps are filled in; `None` stands for the default.
#[derive(Default)]
pub struct NewProjectDraft {
    pub name: String,
    /// The id of the primary connection.
    pub primary: Option<String>,
    /// The device chosen by hand.
    pub device: Option<String>,
    /// The folder typed or browsed by hand.
    pub folder: Option<String>,
    /// The ids of the additional connections.
    pub extra_connections: Vec<String>,
    /// The additional devices, each with its folder: (device, folder).
    pub extra: Vec<(String, String)>,
    pub system: Option<String>,
    /// What the project is about; may stay empty.
    pub idea: String,
}

impl NewProjectDraft {
    /// The chosen primary connection, by default the first connected one.
    pub fn primary_link(&self, source: &dyn Source) -> Option<HarnessLink> {
        source.links().into_iter().find(|link| match &self.primary {
            Some(id) => link.id == *id,
            None => link.state == LinkState::Connected,
        })
    }

    /// The device chosen by hand, otherwise the home device of the primary connection,
    /// otherwise the only device there is.
    pub fn device_name(&self, source: &dyn Source) -> String {
        let home = || Some(self.primary_link(source)?.home_device()?.to_owned());
        let known = self.device.clone().or_else(home);
        known.or_else(|| only_device(source)).unwrap_or_default()
    }

    /// The folder entered by hand, otherwise the one under the work folder by the name.
    pub fn folder_path(&self) -> String {
        let proposed = || format!("{WORK_FOLDER}/{}", self.name.trim());
        self.folder.clone().unwrap_or_else(proposed)
    }

    /// The folder of an existing project: the one entered, by default the work folder.
    pub(super) fn existing_folder(&self) -> String {
        self.folder.clone().unwrap_or_else(|| WORK_FOLDER.to_owned())
    }

    /// Drops the extras that became the primary connection or the main device.
    fn tidy(&mut self, source: &dyn Source) {
        let primary = self.primary_link(source).map(|link| link.id);
        let main = self.device_name(source);
        self.extra_connections.retain(|id| Some(id) != primary.as_ref());
        self.extra.retain(|(device, _)| *device != main);
    }

    /// The chosen system, by default the first one there is to choose.
    pub fn system_name(&self, source: &dyn Source) -> String {
        let first = || Some(source.systems_to_choose().into_iter().next()?.0);
        self.system.clone().or_else(first).unwrap_or_default()
    }
}

/// The one device that is not withdrawn; none when there are several.
fn only_device(source: &dyn Source) -> Option<String> {
    let mut open = source.devices().into_iter().filter(|d| !d.withdrawn);
    let first = open.next()?;
    open.next().is_none().then_some(first.name)
}

/// A value that is changed with the left and right arrows.
pub(super) fn choice(value: String) -> Cell {
    cs(format!("‹ {value} ›"), theme::bright())
}

/// A typed value, with the cursor when its step is selected.
fn typed(value: &str, selected: bool) -> Cell {
    let cursor = if selected { "▏" } else { "" };
    cs(format!("{value}{cursor}"), theme::bright())
}

/// A typed text, or its placeholder while it is empty and not selected.
fn entry(value: &str, placeholder: &str, selected: bool) -> Cell {
    if value.is_empty() && !selected {
        cs(t(placeholder), theme::dim())
    } else {
        typed(value, selected)
    }
}

/// How many extras there are.
fn count(n: usize) -> Cell {
    match n {
        0 => cs(t("newproject.none"), theme::dim()),
        _ => cs(n.to_string(), theme::bright()),
    }
}

/// The lines of the extras under their step, drawn as a tree.
fn branches(table: &Table, lines: Vec<(String, String)>) -> impl Iterator<Item = Row> {
    let last = lines.len();
    let lines = lines.into_iter().enumerate();
    lines.map(move |(at, (label, value))| {
        let prefix = if at + 1 == last { "└─ " } else { "├─ " };
        let cells = vec![c(""), c(label), cs(value, theme::bright())];
        info(cells).t(table).pre(prefix)
    })
}

/// The numbered steps in their order, each with its extras, then the create row.
fn form_rows(app: &App, selected: usize) -> Vec<Row> {
    let (draft, source) = (&app.pages.new_project, app.source.as_ref());
    let links = source.links();
    let label = |id: &String| {
        let found = links.iter().find(|link| link.id == *id);
        found.map_or_else(|| id.clone(), HarnessLink::label)
    };
    let name = entry(&draft.name, "newproject.name_placeholder", selected == NAME);
    let idea = entry(&draft.idea, "newproject.idea_placeholder", selected == IDEA);
    let none = || t("newproject.no_connections");
    let primary = draft.primary_link(source).map_or_else(none, |link| link.label());
    let connections = draft.extra_connections.iter().map(|id| (label(id), String::new()));
    let folder = typed(&draft.folder_path(), selected == FOLDER);
    let steps = [
        ("newproject.step_name", name),
        ("newproject.step_primary", choice(primary)),
        ("newproject.step_device", choice(draft.device_name(source))),
        ("newproject.step_folder", folder),
        ("newproject.step_connections", count(draft.extra_connections.len())),
        ("newproject.step_devices", count(draft.extra.len())),
        ("newproject.step_system", choice(draft.system_name(source))),
        ("newproject.step_idea", idea),
    ];
    // The lines under the two steps of the extras, by the position of the step.
    let mut extras = [(CONNECTIONS, connections.collect()), (DEVICES, draft.extra.clone())]
        .into_iter()
        .peekable();
    let table = Table::new(&[1], &[], 0);
    let mut rows = Vec::new();
    for (at, (key, value)) in steps.into_iter().enumerate() {
        rows.push(item(vec![c((at + 1).to_string()), c(t(key)), value]).t(&table));
        if let Some((_, lines)) = extras.next_if(|(step, _)| *step == at) {
            rows.extend(branches(&table, lines));
        }
    }
    rows.push(blank());
    rows.push(item(vec![c(""), cs(t("newproject.create"), theme::bold())]).t(&table));
    rows.push(blank());
    rows.push(text(t("newproject.create_hint")));
    rows
}

/// The one after `current` among `all`, or before it, round the ends; none of an empty list.
fn neighbour(mut all: Vec<String>, current: &str, forward: bool) -> Option<String> {
    if !forward {
        all.reverse();
    }
    let next = all.iter().position(|one| one == current).map_or(0, |at| at + 1);
    all.iter().cycle().nth(next).cloned()
}

/// Changes the choice of the primary connection, the device or the system step.
pub(super) fn change(draft: &mut NewProjectDraft, source: &dyn Source, step: usize, forward: bool) {
    let (all, current, chosen): (Vec<String>, String, _) = match step {
        PRIMARY => {
            let links = source.links().into_iter();
            let connected = links.filter(|link| link.state == LinkState::Connected);
            let current = draft.primary_link(source).map(|link| link.id);
            let ids = connected.map(|link| link.id).collect();
            (ids, current.unwrap_or_default(), &mut draft.primary)
        }
        DEVICE => {
            let devices = source.devices().into_iter();
            let names = devices.filter(|d| !d.withdrawn).map(|d| d.name).collect();
            (names, draft.device_name(source), &mut draft.device)
        }
        _ => {
            let systems = source.systems_to_choose().into_iter();
            let names = systems.map(|(name, _)| name).collect();
            (names, draft.system_name(source), &mut draft.system)
        }
    };
    if let Some(next) = neighbour(all, &current, forward) {
        *chosen = Some(next);
    }
    draft.tidy(source);
}

/// Creates the folder on the device unless it is there: one level at a time from its nearest
/// existing parent. The home folder and the root count as existing.
fn make_folder(source: &mut dyn Source, device: &str, folder: &str) -> Result<(), Refusal> {
    let mut path = folder.trim_end_matches('/');
    let mut missing = Vec::new();
    while !matches!(path, "" | "~") && !source.folder_exists(device, path) {
        let (parent, name) = path.rsplit_once('/').ok_or(Refusal::Invalid)?;
        missing.push((parent, name));
        path = parent;
    }
    for (parent, name) in missing.into_iter().rev() {
        source.create_folder(device, parent, name)?;
    }
    Ok(())
}

/// The message of a refusal: `because` with the reason when one was given, otherwise `plain`.
pub(super) fn why(refusal: &Refusal, plain: &str, because: &str) -> String {
    match refusal {
        Refusal::Said(reason) => fill(because, &[("reason", reason)]),
        _ => t(plain),
    }
}

/// Whether the source lists a project with this name.
fn listed(source: &dyn Source, name: &str) -> bool {
    source.projects().iter().any(|project| project.name == name)
}

/// Resets the draft, closes the form and says what became of the project.
fn close(app: &mut App, said: String) {
    app.pages.new_project = NewProjectDraft::default();
    app.back();
    app.say(said);
}

/// Creates the project of the draft, on another device than this one its folder first, resets the
/// draft and opens the creation session; without one the form closes and the creation is said.
/// A refused folder or project leaves the draft as it is, unless the project got recorded.
fn create(app: &mut App) {
    let (draft, source) = (&app.pages.new_project, app.source.as_ref());
    let mut named = NewProjectDraft {
        name: draft.name.trim().to_owned(),
        folder: draft.folder.clone(),
        ..NewProjectDraft::default()
    };
    if named.name.is_empty() {
        named.name = UNNAMED.to_owned();
    }
    let project = NewProject {
        folder: named.folder_path(),
        name: named.name,
        primary: draft.primary_link(source).map(|link| link.id).unwrap_or_default(),
        device: draft.device_name(source),
        extra_connections: draft.extra_connections.clone(),
        extra: draft.extra.clone(),
        system: draft.system_name(source),
        idea: draft.idea.trim().to_owned(),
    };
    if project.device != LOCAL_DEVICE
        && let Err(refusal) = make_folder(app.source.as_mut(), &project.device, &project.folder)
    {
        let because = "newproject.folders_refused_because";
        return app.say(why(&refusal, "newproject.folders_refused", because));
    }
    let known = listed(app.source.as_ref(), &project.name);
    let created = || fill("newproject.created", &[("name", &project.name)]);
    match app.source.create_project(&project) {
        Ok(id) if id.is_empty() => close(app, created()),
        Ok(id) => {
            app.pages.new_project = NewProjectDraft::default();
            app.open_session(&id);
        }
        // The core refuses too when it recorded the project but its session did not start.
        Err(refusal) if !known && listed(app.source.as_ref(), &project.name) => {
            let said = match &refusal {
                Refusal::Said(reason) => {
                    let cause = reason
                        .split_once(NOT_STARTED)
                        .map_or(reason.as_str(), |(_, cause)| cause);
                    let values = [("name", project.name.as_str()), ("reason", cause)];
                    fill("newproject.created_no_session", &values)
                }
                _ => created(),
            };
            close(app, said);
        }
        Err(Refusal::Already) => app.say(t("newproject.create_taken")),
        Err(refusal) => {
            let because = "newproject.create_refused_because";
            app.say(why(&refusal, "newproject.create_refused", because));
        }
    }
}

/// The keys of the selected step.
fn step_hints(selected: usize) -> Vec<(String, String)> {
    let (step, back) = (t("newproject.hint_step"), t("newproject.hint_back"));
    let (choose, next) = (t("newproject.hint_choose"), t("newproject.hint_next"));
    let (text, path) = (t("newproject.hint_text"), t("newproject.hint_path"));
    let (browse, remove) = (t("newproject.hint_browse"), t("newproject.hint_remove"));
    let connection = t("newproject.hint_add_connection");
    let device = t("newproject.hint_add_device");
    let mut pairs = vec![("↑↓", &*step)];
    match selected {
        PRIMARY | DEVICE | SYSTEM => pairs.push(("←→", &*choose)),
        FOLDER => pairs.extend([(&*text, &*path), ("→", &*browse)]),
        CONNECTIONS => pairs.extend([("→", &*connection), ("Backspace", &*remove)]),
        DEVICES => pairs.extend([("→", &*device), ("Backspace", &*remove)]),
        _ => {}
    }
    let create = t("newproject.hint_create");
    pairs.push(("Enter", if selected <= IDEA { &*next } else { &*create }));
    pairs.push(("Esc", &*back));
    hints(&pairs)
}

/// The page.
pub struct Newproject;

impl PageImpl for Newproject {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("newproject.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        View {
            rows: form_rows(app, win.sel),
            hints: step_hints(win.sel),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        // The row after the last step is the create row.
        if win.sel == IDEA + 1 {
            create(app);
        }
    }

    fn clear_field(&self, app: &mut App, win: &Win) {
        let draft = &mut app.pages.new_project;
        match win.sel {
            NAME => draft.name.clear(),
            IDEA => draft.idea.clear(),
            FOLDER => draft.folder = Some(String::new()),
            _ => {}
        }
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        let command = key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match (win.sel, key.code) {
            // A Ctrl or Alt combination is not text of the name or the idea.
            (NAME | IDEA, KeyCode::Char(_)) if command => {}
            (IDEA, KeyCode::Char(ch)) => app.pages.new_project.idea.push(ch),
            (IDEA, KeyCode::Backspace) => {
                app.pages.new_project.idea.pop();
            }
            (NAME, KeyCode::Char(ch)) => app.pages.new_project.name.push(ch),
            (NAME, KeyCode::Backspace) => {
                app.pages.new_project.name.pop();
            }
            (FOLDER, KeyCode::Char(ch)) => {
                let draft = &mut app.pages.new_project;
                let mut folder = draft.folder_path();
                folder.push(ch);
                draft.folder = Some(folder);
            }
            (FOLDER, KeyCode::Backspace) => {
                let draft = &mut app.pages.new_project;
                let mut folder = draft.folder_path();
                folder.pop();
                draft.folder = Some(folder);
            }
            (FOLDER, KeyCode::Right) => app.open(Page::Folders(FolderTarget::Main)),
            (CONNECTIONS, KeyCode::Right) => app.open(Page::PickLinks),
            (CONNECTIONS, KeyCode::Backspace) => {
                app.pages.new_project.extra_connections.pop();
            }
            (DEVICES, KeyCode::Right) => app.open(Page::PickDevices),
            (DEVICES, KeyCode::Backspace) => {
                app.pages.new_project.extra.pop();
            }
            (PRIMARY | DEVICE | SYSTEM, KeyCode::Left) => {
                change(&mut app.pages.new_project, app.source.as_ref(), win.sel, false);
            }
            (PRIMARY | DEVICE | SYSTEM, KeyCode::Right) => {
                change(&mut app.pages.new_project, app.source.as_ref(), win.sel, true);
            }
            (NAME..=IDEA, KeyCode::Enter) => {
                if let Some(w) = app.win_mut() {
                    w.sel = win.sel + 1;
                }
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::data::devices::{DeviceInfo, DeviceSource};
    use crate::data::harness::HarnessSource;
    use crate::data::newproject::NewProjectSource;
    use crate::data::projects::{ProjectRow, ProjectState, ProjectsSource};
    use crate::draw::rows::row_text;
    use crate::sample::Sample;
    use crate::shot::{ctrl, press, sample_app, typed};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn the_steps_come_in_order_with_their_defaults() {
        let mut app = sample_app();
        app.pages.new_project.name = "sample-app".to_owned();
        app.pages.new_project.extra_connections = vec!["codex-1".to_owned()];
        app.pages.new_project.extra = vec![("console-linux".to_owned(), "~/builds".to_owned())];
        let view = Newproject.view(&app, &Win::new(Page::NewProject));
        let lines: Vec<String> = view.rows.iter().map(row_text).filter(|line| !line.is_empty()).collect();
        let step = |n: u8, key: &str, value: &str| format!("{n} {} {value}", t(key));
        let expected = [
            step(1, "newproject.step_name", "sample-app▏"),
            step(2, "newproject.step_primary", "‹ Claude Code · account 3 ›"),
            step(3, "newproject.step_device", "‹ desk-linux ›"),
            step(4, "newproject.step_folder", "~/work/sample-app"),
            step(5, "newproject.step_connections", "1"),
            "└─  Codex · account 1 ".to_owned(),
            step(6, "newproject.step_devices", "1"),
            "└─  console-linux ~/builds".to_owned(),
            step(7, "newproject.step_system", "‹ Standard build ›"),
            step(8, "newproject.step_idea", &t("newproject.idea_placeholder")),
            format!(" {}", t("newproject.create")),
            t("newproject.create_hint"),
        ];
        assert_eq!(lines, expected);
        assert_eq!(view.selectable(), 9);
    }

    #[test]
    fn a_changed_primary_changes_the_device_until_it_is_chosen_by_hand() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        let chosen = |app: &App| {
            let (draft, source) = (&app.pages.new_project, app.source.as_ref());
            let primary = draft.primary_link(source).map(|link| link.id);
            (primary.unwrap_or_default(), draft.device_name(source))
        };
        let expect = |primary: &str, device: &str| (primary.to_owned(), device.to_owned());
        typed(&mut app, "sample-apps");
        press(&mut app, &[KeyCode::Backspace, KeyCode::Enter]);
        assert_eq!(app.pages.new_project.name, "sample-app");
        assert_eq!(chosen(&app), expect("claude-3", "desk-linux"));
        press(&mut app, &[KeyCode::Right]);
        assert_eq!(chosen(&app), expect("codex-1", "console-linux"));
        press(&mut app, &[KeyCode::Enter, KeyCode::Right]);
        assert_eq!(chosen(&app), expect("codex-1", "laptop-windows"));
        press(&mut app, &[KeyCode::Up, KeyCode::Right]);
        assert_eq!(chosen(&app), expect("grok-1", "laptop-windows"));
        press(&mut app, &[KeyCode::Right]);
        assert_eq!(chosen(&app), expect("claude-3", "laptop-windows"));
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(chosen(&app), expect("grok-1", "laptop-windows"));
        press(&mut app, &[KeyCode::End, KeyCode::Up, KeyCode::Up, KeyCode::Left]);
        assert_eq!(app.pages.new_project.system.as_deref(), Some("Light build"));
    }

    #[test]
    fn creation_opens_the_session_in_the_folder_and_resets_the_draft() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        typed(&mut app, "sample-app");
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        let session = app.cur_session();
        let place = session.as_ref().map(|s| (s.project.as_deref(), s.dir.as_str()));
        assert_eq!(place, Some((Some("sample-app"), "~/work/sample-app")));
        assert!(app.stack.is_empty() && !app.home);
        assert!(app.pages.new_project.name.is_empty());
    }

    fn with_extras() -> App {
        let mut app = sample_app();
        app.go(Page::NewProject);
        let draft = &mut app.pages.new_project;
        draft.extra_connections = vec!["codex-1".to_owned(), "grok-1".to_owned()];
        let extra = |device: &str| (device.to_owned(), "~/builds".to_owned());
        draft.extra = vec![extra("console-linux"), extra("laptop-windows")];
        app
    }

    fn extras(app: &App) -> (Vec<&str>, Vec<&str>) {
        let draft = &app.pages.new_project;
        let connections = draft.extra_connections.iter().map(String::as_str);
        let devices = draft.extra.iter().map(|(device, _)| device.as_str());
        (connections.collect(), devices.collect())
    }

    #[test]
    fn backspace_edits_the_folder_and_removes_the_last_extra() {
        let mut app = with_extras();
        app.pages.new_project.name = "sample-app".to_owned();
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down]);
        press(&mut app, &[KeyCode::Backspace, KeyCode::Backspace]);
        typed(&mut app, "i");
        assert_eq!(app.pages.new_project.folder_path(), "~/work/sample-ai");
        press(&mut app, &[KeyCode::Down, KeyCode::Backspace]);
        assert_eq!(extras(&app), (vec!["codex-1"], vec!["console-linux", "laptop-windows"]));
        press(&mut app, &[KeyCode::Down, KeyCode::Backspace]);
        assert_eq!(extras(&app), (vec!["codex-1"], vec!["console-linux"]));
        press(&mut app, &[KeyCode::Right]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::PickDevices));
        press(&mut app, &[KeyCode::Esc, KeyCode::Up, KeyCode::Right]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::PickLinks));
        press(&mut app, &[KeyCode::Esc, KeyCode::Up, KeyCode::Right]);
        let folders = Page::Folders(FolderTarget::Main);
        assert_eq!(app.win().map(|w| &w.page), Some(&folders));
    }

    #[test]
    fn extras_equal_to_the_primary_or_the_main_device_are_dropped() {
        let mut app = with_extras();
        press(&mut app, &[KeyCode::Down, KeyCode::Right]);
        assert_eq!(extras(&app), (vec!["grok-1"], vec!["laptop-windows"]));
        press(&mut app, &[KeyCode::Down, KeyCode::Right]);
        assert_eq!(extras(&app), (vec!["grok-1"], vec![]));
    }

    #[test]
    fn keys_with_ctrl_or_alt_do_not_type_into_the_name() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        typed(&mut app, "app");
        ctrl(&mut app, 'x');
        app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::ALT));
        assert_eq!(app.pages.new_project.name, "app");
        app.handle_key(KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT));
        assert_eq!(app.pages.new_project.name, "appS");
    }

    #[test]
    fn the_device_step_skips_a_withdrawn_device() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        assert!(app.source.withdraw_device("console-linux").is_ok());
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Right]);
        let device = |app: &App| app.pages.new_project.device_name(app.source.as_ref());
        assert_eq!(device(&app), "laptop-windows");
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(device(&app), "desk-linux");
    }

    /// A source with the sample connections and devices, as the link carries them: no
    /// connection says its devices. It creates projects without a session.
    pub(in crate::pages) struct Bare {
        links: Vec<HarnessLink>,
        devices: Vec<DeviceInfo>,
        /// The one folder that is there; not even the home folder is listed.
        there: &'static str,
        refuses: Option<Refusal>,
        /// The answer to a new project instead of its creation.
        pub(in crate::pages) answer: Option<Refusal>,
        /// Whether a new project is listed afterwards, whatever the answer.
        records: bool,
        /// The names of the listed projects.
        listed: Vec<String>,
        /// The folders and projects asked for, in their order.
        pub(in crate::pages) asked: Rc<RefCell<Vec<String>>>,
    }

    impl NewProjectSource for Bare {
        fn folder_exists(&self, _device: &str, path: &str) -> bool {
            path == self.there
        }

        fn create_folder(&mut self, _device: &str, parent: &str, name: &str) -> Result<String, Refusal> {
            let path = format!("{parent}/{name}");
            self.asked.borrow_mut().push(path.clone());
            self.refuses.clone().map_or(Ok(path), Err)
        }

        fn create_project(&mut self, project: &NewProject) -> Result<String, Refusal> {
            self.asked.borrow_mut().push(project.name.clone());
            if self.records {
                self.listed.push(project.name.clone());
            }
            if !project.idea.is_empty() {
                self.asked.borrow_mut().push(project.idea.clone());
            }
            self.answer.clone().map_or(Ok(String::new()), Err)
        }
    }

    impl HarnessSource for Bare {
        fn links(&self) -> Vec<HarnessLink> {
            self.links.clone()
        }
    }

    impl DeviceSource for Bare {
        fn devices(&self) -> Vec<DeviceInfo> {
            self.devices.clone()
        }
    }

    impl crate::data::sessions::SessionsSource for Bare {}
    impl crate::data::work::WorkSource for Bare {}
    impl crate::data::notices::NoticeSource for Bare {}
    impl ProjectsSource for Bare {
        fn projects(&self) -> Vec<ProjectRow> {
            let row = |name: &String| ProjectRow {
                name: name.clone(),
                system: String::new(),
                sessions: 0,
                main_green: None,
                state: ProjectState::Creating,
            };
            self.listed.iter().map(row).collect()
        }

        fn add_existing(&mut self, folder: &str, device: &str, connection: &str, system: &str) -> Result<(), Refusal> {
            let sent = [folder, device, connection, system].join("|");
            self.asked.borrow_mut().push(sent);
            self.answer.clone().map_or(Ok(()), Err)
        }
    }
    impl crate::data::card::CardSource for Bare {
        fn systems_to_choose(&self) -> Vec<(String, String)> {
            Sample::default().systems_to_choose()
        }
    }
    impl crate::data::processes::ProcessSource for Bare {}
    impl crate::data::systems::SystemsSource for Bare {}
    impl crate::data::norms::NormsSource for Bare {}
    impl crate::data::settings::SettingsSource for Bare {}

    pub(in crate::pages) fn bare() -> Bare {
        let sample = Sample::default();
        let mut links = sample.links();
        links.iter_mut().for_each(|link| link.devices.clear());
        let devices = sample.devices();
        Bare {
            links,
            devices,
            there: "",
            refuses: None,
            answer: None,
            records: false,
            listed: Vec::new(),
            asked: Rc::default(),
        }
    }

    /// A device that is not this one.
    const OTHER: &str = "console-linux";

    /// Creates a project in the folder of the device over the projects page; gives the app and
    /// what was asked.
    fn created_over(source: Bare, device: &str, folder: &str) -> (App, Vec<String>) {
        let asked = Rc::clone(&source.asked);
        let mut app = App::new(Box::new(source));
        app.go(Page::Projects);
        app.open(Page::NewProject);
        app.pages.new_project.name = "sample-app".to_owned();
        app.pages.new_project.device = Some(device.to_owned());
        app.pages.new_project.folder = Some(folder.to_owned());
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        let asked = asked.borrow().clone();
        (app, asked)
    }

    #[test]
    fn missing_folders_are_made_level_by_level_and_the_creation_is_said() {
        let (app, asked) = created_over(bare(), OTHER, "~/work/sample-app/");
        assert_eq!(asked, ["~/work", "~/work/sample-app", "sample-app"]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Projects));
        let said = fill("newproject.created", &[("name", "sample-app")]);
        assert_eq!(app.toast, Some(said));
        assert!(app.pages.new_project.name.is_empty());
        let source = Bare {
            there: "/srv",
            ..bare()
        };
        let (_, asked) = created_over(source, OTHER, "/srv/apps/one");
        assert_eq!(asked, ["/srv/apps", "/srv/apps/one", "sample-app"]);
        let source = Bare {
            there: "~/old",
            ..bare()
        };
        assert_eq!(created_over(source, OTHER, "~/old").1, ["sample-app"]);
    }

    #[test]
    fn on_this_device_no_folder_is_asked_for_even_when_the_creation_is_refused() {
        let (_, asked) = created_over(bare(), LOCAL_DEVICE, "~/work/sample-app");
        assert_eq!(asked, ["sample-app"]);
        let source = Bare {
            refuses: Some(Refusal::Invalid),
            answer: Some(Refusal::Invalid),
            ..bare()
        };
        let (app, asked) = created_over(source, LOCAL_DEVICE, "~/work/sample-app");
        assert_eq!(asked, ["sample-app"]);
        assert_eq!(app.toast, Some(t("newproject.create_refused")));
        assert_eq!(app.pages.new_project.name, "sample-app");
    }

    #[test]
    fn a_refused_folder_is_said_and_no_project_is_created() {
        let source = Bare {
            refuses: Some(Refusal::Invalid),
            ..bare()
        };
        let (app, asked) = created_over(source, OTHER, "~/work/sample-app");
        assert_eq!(asked, ["~/work"]);
        assert_eq!(app.toast, Some(t("newproject.folders_refused")));
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewProject));
        assert_eq!(app.pages.new_project.name, "sample-app");
    }

    #[test]
    fn a_refusal_with_a_reason_says_it_and_keeps_the_draft() {
        let said = || Some(Refusal::Said("no room".to_owned()));
        let folder = Bare {
            refuses: said(),
            ..bare()
        };
        let project = Bare {
            answer: said(),
            ..bare()
        };
        let cases = [
            (folder, "newproject.folders_refused_because"),
            (project, "newproject.create_refused_because"),
        ];
        for (source, key) in cases {
            let (app, _) = created_over(source, OTHER, "~/work/sample-app");
            assert_eq!(app.toast, Some(fill(key, &[("reason", "no room")])));
            assert!(app.toast.is_some_and(|text| text.contains("no room")));
            assert_eq!(app.pages.new_project.name, "sample-app");
        }
    }

    #[test]
    fn a_recorded_project_without_a_session_closes_the_form_with_the_reason() {
        let core = "the project was created, but its creation session did not start: no session";
        let source = Bare {
            answer: Some(Refusal::Said(core.to_owned())),
            records: true,
            ..bare()
        };
        let (app, _) = created_over(source, OTHER, "~/work/sample-app");
        let values = [("name", "sample-app"), ("reason", "no session")];
        assert_eq!(app.toast, Some(fill("newproject.created_no_session", &values)));
        let said = app.toast.unwrap_or_default();
        assert_eq!(said.matches("no session").count(), 1);
        assert!(!said.contains(NOT_STARTED));
        assert_eq!(app.stack.last().map(|w| &w.page), Some(&Page::Projects));
        assert!(app.pages.new_project.name.is_empty());
    }

    #[test]
    fn the_typed_idea_reaches_the_action() {
        let source = bare();
        let asked = Rc::clone(&source.asked);
        let mut app = App::new(Box::new(source));
        app.go(Page::NewProject);
        app.pages.new_project.name = "sample-app".to_owned();
        app.pages.new_project.device = Some(LOCAL_DEVICE.to_owned());
        press(&mut app, &[KeyCode::End, KeyCode::Up]);
        typed(&mut app, "a shop botx");
        ctrl(&mut app, 'z');
        press(&mut app, &[KeyCode::Backspace, KeyCode::Enter, KeyCode::Enter]);
        assert_eq!(*asked.borrow(), ["sample-app", "a shop bot"]);
        assert!(app.pages.new_project.idea.is_empty());
    }

    #[test]
    fn a_taken_name_keeps_the_draft() {
        let source = Bare {
            answer: Some(Refusal::Already),
            listed: vec!["sample-app".to_owned()],
            ..bare()
        };
        let (app, _) = created_over(source, OTHER, "~/work/sample-app");
        assert_eq!(app.toast, Some(t("newproject.create_taken")));
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewProject));
        assert_eq!(app.pages.new_project.name, "sample-app");
    }

    #[test]
    fn the_only_device_is_the_default_without_a_home_device() {
        let mut source = bare();
        let mut draft = NewProjectDraft::default();
        assert_eq!(draft.device_name(&source), "");
        source.devices[0].withdrawn = true;
        assert_eq!(draft.device_name(&source), "");
        source.devices[2].withdrawn = true;
        assert_eq!(draft.device_name(&source), "console-linux");
        draft.device = Some("laptop-windows".to_owned());
        assert_eq!(draft.device_name(&source), "laptop-windows");
        draft.device = None;
        source.links[2].devices = vec!["desk-linux".to_owned()];
        assert_eq!(draft.device_name(&source), "desk-linux");
        source.links.clear();
        source.devices.clear();
        assert_eq!(draft.device_name(&source), "");
    }

    #[test]
    fn the_hints_follow_the_selected_step() {
        let pair = |key: &str, text: &str| (key.to_owned(), t(text));
        let choose = || vec![pair("←→", "newproject.hint_choose")];
        let remove = || pair("Backspace", "newproject.hint_remove");
        let own = [
            (NAME, vec![]),
            (PRIMARY, choose()),
            (DEVICE, choose()),
            (
                FOLDER,
                vec![
                    (t("newproject.hint_text"), t("newproject.hint_path")),
                    pair("→", "newproject.hint_browse"),
                ],
            ),
            (CONNECTIONS, vec![pair("→", "newproject.hint_add_connection"), remove()]),
            (DEVICES, vec![pair("→", "newproject.hint_add_device"), remove()]),
            (SYSTEM, choose()),
            (IDEA, vec![]),
            (IDEA + 1, vec![]),
        ];
        for (step, keys) in own {
            let enter = if step <= IDEA {
                "newproject.hint_next"
            } else {
                "newproject.hint_create"
            };
            let mut expected = vec![pair("↑↓", "newproject.hint_step")];
            expected.extend(keys);
            expected.extend([pair("Enter", enter), pair("Esc", "newproject.hint_back")]);
            assert_eq!(step_hints(step), expected, "step {step}");
        }
    }
}
