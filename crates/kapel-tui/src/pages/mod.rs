//! The page and window types of the interface (R-120, R-129).

pub mod device_new;
pub mod folders;
pub mod newproject;

use crate::app::{App, EditKind};
use crate::draw::view::View;
use ratatui::crossterm::event::KeyEvent;

/// Where the folder browser puts the chosen folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderTarget {
    Main,
    Extra(String),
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
    Work { project: String, work: String },
    SystemPicker(String),
    NewProject,
    PickLinks,
    PickDevices,
    Folders(FolderTarget),
    Processes,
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
    pub tab: usize,
    pub peek: bool,
    pub query: String,
    pub searching: bool,
    pub filter: usize,
}

impl Win {
    pub fn new(page: Page) -> Win {
        Win {
            page,
            sel: 0,
            tab: 0,
            peek: false,
            query: String::new(),
            searching: false,
            filter: 0,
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

/// The page that does nothing yet; every page uses it until it gets its own module.
pub struct Stub;

impl PageImpl for Stub {}

/// The implementation of a page.
pub fn implementation(_page: &Page) -> &'static dyn PageImpl {
    &Stub
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;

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
            Page::Work {
                project: name(),
                work: name(),
            },
            Page::SystemPicker(name()),
            Page::NewProject,
            Page::PickLinks,
            Page::PickDevices,
            Page::Folders(FolderTarget::Main),
            Page::Folders(FolderTarget::Extra(name())),
            Page::Processes,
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
            assert!(implementation(&win.page).crumb(&app, &win, true).is_empty());
        }
    }
}
