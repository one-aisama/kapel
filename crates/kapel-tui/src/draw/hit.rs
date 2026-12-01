//! What a click on a drawn place means (R-121).

/// The action of a clickable rectangle of the last frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Menu,
    HomeRow(usize),
    /// Left part of the top line: the session picker.
    Place,
    Notices,
    Prev,
    Next,
    Row(usize),
    Tab(usize),
    Close,
    Slash(usize),
    /// Answer key under the item with this index in the Notifications window.
    Answer(usize, char),
}
