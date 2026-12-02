//! The state of the new project draft.

/// The draft of a new project while its steps are filled in.
#[derive(Default)]
pub struct NewProjectDraft {
    pub name: String,
}

/// The page.
pub struct Newproject;

impl crate::pages::PageImpl for Newproject {}
