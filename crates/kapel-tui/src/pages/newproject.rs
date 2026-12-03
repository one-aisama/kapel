//! The new project form: the draft of its steps and their view (R-142).

use crate::app::App;
use crate::data::card::LinkState;
use crate::data::harness::HarnessLink;
use crate::draw::rows::{Cell, Row, Table, blank, c, cs, info, item, text};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::source::Source;
use crate::text::t;
use crate::theme;

/// The folder the folders of new projects are proposed in.
const WORK_FOLDER: &str = "~/work";
/// The positions of the typed steps, which show a cursor when selected.
const NAME: usize = 0;
const FOLDER: usize = 3;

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
}

impl NewProjectDraft {
    /// The chosen primary connection, by default the first connected one.
    pub fn primary_link(&self, source: &dyn Source) -> Option<HarnessLink> {
        source.links().into_iter().find(|link| match &self.primary {
            Some(id) => link.id == *id,
            None => link.state == LinkState::Connected,
        })
    }

    /// The device chosen by hand, otherwise the home device of the primary connection.
    pub fn device_name(&self, source: &dyn Source) -> String {
        let home = || Some(self.primary_link(source)?.home_device()?.to_owned());
        self.device.clone().or_else(home).unwrap_or_default()
    }

    /// The folder entered by hand, otherwise the one under the work folder by the name.
    pub fn folder_path(&self) -> String {
        let proposed = || format!("{WORK_FOLDER}/{}", self.name.trim());
        self.folder.clone().unwrap_or_else(proposed)
    }

    /// The chosen system, by default the first one there is to choose.
    pub fn system_name(&self, source: &dyn Source) -> String {
        let first = || Some(source.systems_to_choose().into_iter().next()?.0);
        self.system.clone().or_else(first).unwrap_or_default()
    }
}

/// A value that is changed with the left and right arrows.
fn choice(value: String) -> Cell {
    cs(format!("‹ {value} ›"), theme::bright())
}

/// A typed value, with the cursor when its step is selected.
fn typed(value: &str, selected: bool) -> Cell {
    let cursor = if selected { "▏" } else { "" };
    cs(format!("{value}{cursor}"), theme::bright())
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
    let name = if draft.name.is_empty() && selected != NAME {
        cs(t("newproject.name_placeholder"), theme::dim())
    } else {
        typed(&draft.name, selected == NAME)
    };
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
    ];
    // The lines under the two steps of the extras, by the position of the step.
    let mut extras = [(4, connections.collect()), (5, draft.extra.clone())]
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

/// The page.
pub struct Newproject;

impl PageImpl for Newproject {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("newproject.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let pairs = [
            ("↑↓", &*t("newproject.hint_step")),
            ("Esc", &*t("newproject.hint_back")),
        ];
        View {
            rows: form_rows(app, win.sel),
            hints: hints(&pairs),
            ..View::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::rows::row_text;
    use crate::pages::Page;
    use crate::shot::sample_app;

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
            format!(" {}", t("newproject.create")),
            t("newproject.create_hint"),
        ];
        assert_eq!(lines, expected);
        assert_eq!(view.selectable(), 8);
    }
}
