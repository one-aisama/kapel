//! The page and window types of the interface (R-120, R-129).

pub mod addexisting;
pub mod attempt;
pub mod card;
pub mod connect;
pub mod device;
pub mod device_new;
pub mod folders;
pub mod harness;
pub mod harness_new;
pub mod new_session;
pub mod newproject;
pub mod norms;
pub mod notices;
pub mod pick;
pub mod processes;
pub mod projects;
pub mod quit;
pub mod run;
pub mod sessions;
pub mod settings;
pub mod stallline;
pub mod switch;
pub mod system;
pub mod system_picker;
pub mod systems;
pub mod work;

use crate::app::{App, EditKind};
use crate::draw::view::View;
use ratatui::crossterm::event::KeyEvent;
use std::collections::BTreeSet;

/// Where the folder browser puts the chosen folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderTarget {
    Main,
    Extra(String),
    /// The folder of the existing project to add.
    Existing,
}

/// A page of the interface; projects, works, devices and systems are named by string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Sessions,
    Switch,
    Notices,
    Quit,
    Projects,
    Project(String),
    Norms(String),
    Work { project: String, work: String },
    SystemPicker(String),
    LinkPick(String),
    NewProject,
    AddExisting,
    NewSession,
    PickLinks,
    PickDevices,
    Folders(FolderTarget),
    Processes,
    Run { project: String, run: String },
    Attempt { project: String, unit: String },
    Connect,
    Device(String),
    DeviceNew,
    Harness(String),
    HarnessNew,
    Systems,
    System(String),
    Settings,
}

/// One window of the stack.
#[derive(Clone, Debug)]
pub struct Win {
    pub page: Page,
    pub sel: usize,
    /// Line offset inside the selected item when it is taller than the list.
    pub line: usize,
    pub tab: usize,
    pub peek: bool,
    pub query: String,
    pub searching: bool,
    pub filter: usize,
    /// The names of the rows that are opened in place.
    pub open: BTreeSet<String>,
    /// The account label typed on the new connection page; it goes away with the window.
    pub label: String,
    /// The login folder typed on that page.
    pub dir: String,
    /// Whether the login folder, not the label, takes the typing.
    pub dir_field: bool,
}

impl Win {
    pub fn new(page: Page) -> Win {
        Win {
            page,
            sel: 0,
            line: 0,
            tab: 0,
            peek: false,
            query: String::new(),
            searching: false,
            filter: 0,
            open: BTreeSet::new(),
            label: String::new(),
            dir: String::new(),
            dir_field: false,
        }
    }
}

/// What a page does; a page overrides only what it needs.
pub trait PageImpl {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        String::new()
    }

    fn view(&self, _app: &App, _win: &Win) -> View {
        View::default()
    }

    fn enter(&self, _app: &mut App, _win: &Win) {}

    fn action(&self, _app: &mut App, _win: &Win, _key: char) {}

    fn form_key(&self, _app: &mut App, _win: &Win, _key: KeyEvent) -> bool {
        false
    }

    /// Empties the text field under the cursor, if there is one.
    fn clear_field(&self, _app: &mut App, _win: &Win) {}

    fn commit_edit(&self, _app: &mut App, _win: &Win, _kind: EditKind, _text: &str) {}

    /// A click on a row: select it and open it.
    fn row_click(&self, app: &mut App, win: &Win, row: usize) {
        let win = Win {
            sel: row,
            ..win.clone()
        };
        self.enter(app, &win);
    }
}

/// The implementation of a page.
pub fn implementation(page: &Page) -> &'static dyn PageImpl {
    match page {
        Page::Sessions => &sessions::Sessions,
        Page::Switch => &switch::Switch,
        Page::Notices => &notices::Notices,
        Page::Quit => &quit::Quit,
        Page::Projects => &projects::Projects,
        Page::Work { .. } => &work::Work,
        Page::SystemPicker(_) => &system_picker::SystemPicker,
        Page::LinkPick(_) => &card::linkpick::LinkPick,
        Page::PickLinks => &pick::PickLinks,
        Page::PickDevices => &pick::PickDevices,
        Page::Processes => &processes::Processes,
        Page::Run { .. } => &run::Run,
        Page::Attempt { .. } => &attempt::Attempt,
        Page::Device(_) => &device::Device,
        Page::Harness(_) => &harness::Harness,
        Page::HarnessNew => &harness_new::HarnessNew,
        Page::Systems => &systems::Systems,
        Page::System(_) => &system::System,
        Page::Settings => &settings::Settings,
        Page::Project(_) => &card::Card,
        Page::Norms(_) => &norms::Norms,
        Page::NewProject => &newproject::Newproject,
        Page::AddExisting => &addexisting::AddExisting,
        Page::NewSession => &new_session::NewSession,
        Page::Folders(_) => &folders::Folders,
        Page::Connect => &connect::Connect,
        Page::DeviceNew => &device_new::DeviceNew,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;
    use crate::text::t;

    #[test]
    fn every_page_has_an_implementation() {
        let name = || "x".to_owned();
        let pages = [
            Page::Sessions,
            Page::Switch,
            Page::Notices,
            Page::Quit,
            Page::Projects,
            Page::Project(name()),
            Page::Norms(name()),
            Page::Work {
                project: name(),
                work: name(),
            },
            Page::SystemPicker(name()),
            Page::LinkPick(name()),
            Page::NewProject,
            Page::AddExisting,
            Page::NewSession,
            Page::PickLinks,
            Page::PickDevices,
            Page::Folders(FolderTarget::Main),
            Page::Folders(FolderTarget::Extra(name())),
            Page::Processes,
            Page::Run {
                project: name(),
                run: name(),
            },
            Page::Attempt {
                project: name(),
                unit: name(),
            },
            Page::Connect,
            Page::Device(name()),
            Page::DeviceNew,
            Page::Harness(name()),
            Page::HarnessNew,
            Page::Systems,
            Page::System(name()),
            Page::Settings,
        ];
        let app = App::new(Box::new(Offline));
        for page in pages {
            let win = Win::new(page);
            let key = match win.page {
                Page::Notices => Some("notices.crumb"),
                Page::Quit => Some("notices.quit_exit"),
                Page::Projects => Some("projects.crumb"),
                _ => None,
            };
            let crumb = implementation(&win.page).crumb(&app, &win, true);
            match key {
                Some(key) => {
                    assert_eq!(crumb, t(key), "{:?}", win.page);
                    assert_ne!(crumb, key, "no text for {key}");
                }
                // A page may gain a crumb: empty or a locale text, never a raw key.
                None => assert!(!crumb.contains(".crumb"), "{:?}: {crumb}", win.page),
            }
        }
    }
}
