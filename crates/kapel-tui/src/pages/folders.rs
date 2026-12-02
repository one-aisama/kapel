//! The state of the folder browser state.

/// The folder the browser shows.
#[derive(Default)]
pub struct Browse {
    pub dir: String,
}

/// The page.
pub struct Folders;

impl crate::pages::PageImpl for Folders {}
