//! The state of the interface: what the pages read and change (R-120, R-121).

use crate::data::sessions::SessionInfo;
use crate::draw::hit::Hit;
use crate::draw::modal::Marks;
use crate::nocore::CoreAccess;
use crate::pages::device_new::DeviceForm;
use crate::pages::folders::Browse;
use crate::pages::new_session::NewSessionForm;
use crate::pages::newproject::NewProjectDraft;
use crate::pages::{Page, Win, implementation, switch};
use crate::source::Source;
use crate::text::t;
use ratatui::layout::Rect;
use std::cell::RefCell;
use std::time::Instant;

/// What a text entry edits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind {
    Override,
    Remark,
    NewFolder,
    Limit,
    RoleModel,
    UsageAction,
}

/// A text entry in progress: what it edits, the key of its label and the text.
#[derive(Clone, Debug)]
pub struct Edit {
    pub kind: EditKind,
    pub label: String,
    pub text: String,
}

/// The state that belongs to one page.
#[derive(Default)]
pub struct PageStates {
    pub new_project: NewProjectDraft,
    pub add_existing: NewProjectDraft,
    pub new_session: NewSessionForm,
    pub device_form: DeviceForm,
    pub folders: Browse,
}

pub struct App {
    pub source: Box<dyn Source>,
    /// Id of the session that is the work area.
    pub session: Option<String>,
    pub input: String,
    pub stack: Vec<Win>,
    pub help: bool,
    pub home: bool,
    pub home_sel: usize,
    pub slash_sel: usize,
    pub confirm: Option<String>,
    /// The confirm text of the previous key press: the same action may now run.
    pub(crate) armed: Option<String>,
    pub toast: Option<String>,
    /// Ids of the notification rows the last draw showed, in row order.
    pub seen_notices: RefCell<Vec<String>>,
    pub edit: Option<Edit>,
    pub theme: usize,
    pub bg: usize,
    pub scroll: usize,
    pub quit: bool,
    pub hits: Vec<(Rect, Hit)>,
    pub marks: Marks,
    pub pages: PageStates,
    /// Set while no core is linked and one is awaited.
    pub waiting: Option<Box<dyn CoreAccess>>,
    /// The access of the linked core, asked whether it is still alive.
    pub(crate) linked: Option<Box<dyn CoreAccess>>,
    /// The awaited core accepted the last try to connect but did not answer it.
    pub(crate) core_busy: bool,
    /// The time of the last try to connect to the awaited core or to ask the linked one.
    pub(crate) tried: Option<Instant>,
}

impl App {
    /// The state of a fresh start: the home screen over the source.
    pub fn new(source: Box<dyn Source>) -> App {
        App {
            source,
            session: None,
            input: String::new(),
            stack: Vec::new(),
            help: false,
            home: true,
            home_sel: 0,
            slash_sel: 0,
            confirm: None,
            armed: None,
            toast: None,
            seen_notices: RefCell::new(Vec::new()),
            edit: None,
            theme: 0,
            bg: 0,
            scroll: 0,
            quit: false,
            hits: Vec::new(),
            marks: Marks::default(),
            pages: PageStates::default(),
            waiting: None,
            linked: None,
            core_busy: false,
            tried: None,
        }
    }

    pub fn open(&mut self, page: Page) {
        if page == Page::Notices {
            self.seen_notices.borrow_mut().clear();
        }
        self.stack.push(Win::new(page));
    }

    /// Replaces the whole window stack with one root page.
    pub fn go(&mut self, page: Page) {
        self.stack.clear();
        self.open(page);
    }

    pub fn go_home(&mut self) {
        self.stack.clear();
        self.input.clear();
        self.home = true;
        self.home_sel = 0;
    }

    pub fn back(&mut self) {
        self.stack.pop();
    }

    pub fn win(&self) -> Option<&Win> {
        self.stack.last()
    }

    pub fn win_mut(&mut self) -> Option<&mut Win> {
        self.stack.last_mut()
    }

    /// Makes the session with this id the work area; an unknown id changes nothing.
    pub fn open_session(&mut self, id: &str) {
        if self.find_session(id).is_some() {
            self.stack.clear();
            self.show_session(id.to_owned());
        }
    }

    fn show_session(&mut self, id: String) {
        self.session = Some(id);
        self.scroll = 0;
        self.home = false;
    }

    pub fn cur_session(&self) -> Option<SessionInfo> {
        self.find_session(self.session.as_deref()?)
    }

    fn find_session(&self, id: &str) -> Option<SessionInfo> {
        self.sessions_with(Some(id)).into_iter().find(|s| s.id == id)
    }

    /// Outside sessions are asked for only when the id is of one.
    pub(crate) fn sessions_with(&self, id: Option<&str>) -> Vec<SessionInfo> {
        if id.is_some_and(|id| id.starts_with("outside/")) {
            self.source.all_sessions()
        } else {
            self.source.sessions()
        }
    }

    /// The session picker, with the selection on the current session.
    pub fn open_switch(&mut self) {
        let sel = switch::position(self);
        self.go(Page::Switch);
        if let Some(w) = self.win_mut() {
            w.sel = sel;
        }
    }

    /// Steps to the next or previous session of the source, round its ends.
    pub fn switch_session(&mut self, step: isize) {
        let mut all = self.sessions_with(self.session.as_deref());
        if all.is_empty() {
            return;
        }
        let at = all.iter().position(|s| Some(&s.id) == self.session.as_ref());
        // With no current session a step forward gives the first one, a step back the last.
        let from = at.map_or(if step > 0 { -1 } else { 0 }, |i| i as isize);
        let to = (from + step).rem_euclid(all.len() as isize) as usize;
        self.show_session(all.swap_remove(to).id);
    }

    /// The card of the project with this name on the given tab, over the list of projects.
    pub fn project_page(&mut self, name: &str, tab: usize) {
        if self.source.projects().iter().any(|p| p.name == name) {
            self.go(Page::Projects);
            self.open(Page::Project(name.to_owned()));
            if let Some(w) = self.win_mut() {
                w.tab = tab;
            }
        }
    }

    /// A dangerous action: true only on the second press of the same action.
    pub fn dangerous(&mut self, key: &str) -> bool {
        let text = t(key);
        if self.armed.take().as_ref() == Some(&text) {
            return true;
        }
        self.confirm = Some(text);
        false
    }

    pub fn say(&mut self, text: impl Into<String>) {
        self.toast = Some(text.into());
    }

    /// The path in the window title, made of the crumbs of the stack.
    pub fn title(&self) -> String {
        let crumb = |(i, w): (usize, &Win)| implementation(&w.page).crumb(self, w, i + 1 == self.stack.len());
        let crumbs: Vec<_> = self.stack.iter().enumerate().map(crumb).collect();
        crumbs.join(" › ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Offline;

    #[test]
    fn new_app_is_at_home_with_default_pages() {
        let app = App::new(Box::new(Offline));
        assert!(app.home && app.stack.is_empty() && app.session.is_none());
        assert!(app.pages.new_project.name.is_empty());
        assert!(app.pages.device_form.fields.is_empty());
        assert!(app.pages.folders.dir.is_empty());
    }

    #[test]
    fn open_then_back_goes_one_level_up() {
        let mut app = App::new(Box::new(Offline));
        app.open(Page::Projects);
        app.open(Page::Settings);
        app.back();
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Projects));
        app.back();
        assert!(app.win().is_none() && app.cur_session().is_none());
    }

    #[test]
    fn dangerous_needs_two_presses() {
        let mut app = App::new(Box::new(Offline));
        let key = "common.too_small";
        assert!(!app.dangerous(key));
        assert_eq!(app.confirm, Some(t(key)));
        // What the next key press does before the action runs again.
        app.armed = app.confirm.take();
        assert!(app.dangerous(key));
        assert!(!app.dangerous(key));
    }
}
