//! The state of the interface: what the pages read and change (R-120, R-121).

use crate::draw::hit::Hit;
use crate::draw::modal::Marks;
use crate::pages::Win;
use crate::pages::device_new::DeviceForm;
use crate::pages::folders::Browse;
use crate::pages::newproject::NewProjectDraft;
use crate::source::Source;
use ratatui::layout::Rect;

/// What a text entry edits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EditKind {
    Override,
    Remark,
    NewFolder,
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
    pub toast: Option<String>,
    pub edit: Option<Edit>,
    pub theme: usize,
    pub bg: usize,
    pub scroll: usize,
    pub quit: bool,
    pub hits: Vec<(Rect, Hit)>,
    pub marks: Marks,
    pub pages: PageStates,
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
            toast: None,
            edit: None,
            theme: 0,
            bg: 0,
            scroll: 0,
            quit: false,
            hits: Vec::new(),
            marks: Marks::default(),
            pages: PageStates::default(),
        }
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
}
