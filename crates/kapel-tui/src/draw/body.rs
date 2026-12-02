//! Body of a window: the rows of its page (R-121).

use super::hit::Hit;
use super::modal::Marks;
use super::view::View;
use super::window::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

/// Draws the rows of the view into `area`: the rows between the borders that are left under
/// the tab and search rows. Empty for now.
pub fn body(
    _buf: &mut Buffer,
    _frame: &Frame,
    _area: Rect,
    _view: &View,
    _sel: usize,
    _hits: &mut Vec<(Rect, Hit)>,
    _marks: &mut Marks,
) {
}
