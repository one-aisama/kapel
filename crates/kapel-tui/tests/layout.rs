//! Layout of the windows over every window shot: one state column and centred windows (R-121, R-122).

use kapel_tui::shot::render_grid;
use kapel_tui::shotlist::{WINDOW_IDS, app_for};

#[test]
fn the_state_column_ends_at_one_x_in_every_table() {
    for (width, height) in [(160, 48), (100, 30), (200, 60)] {
        let mut tables = 0;
        for &id in WINDOW_IDS {
            let mut app = app_for(id).expect(id);
            let grid = render_grid(&mut app, width, height);
            let window = app.marks.win.expect(id);
            let (_, last) = app.marks.content.expect(id);
            tables += usize::from(!app.marks.state.is_empty());
            for &(y, x) in &app.marks.state {
                let at = format!("{id} at {width}x{height}, row {y}");
                assert_eq!(x, last - 2, "{at}: the state ends elsewhere");
                let row = &grid[usize::from(y)];
                assert_ne!(row[usize::from(x)], " ", "{at}: no state at the edge");
                for k in x + 1..window.right() - 1 {
                    // The last content column also holds the scroll bar of a long list.
                    let cell = row[usize::from(k)].as_str();
                    let bar = k == last && cell == "┃";
                    assert!(cell == " " || bar, "{at}: {cell:?} right of the state");
                }
            }
        }
        assert!(tables >= 10, "{width}x{height}: {tables} tables with states");
    }
}

#[test]
fn windows_are_centred() {
    for (width, height) in [(160, 48), (100, 30), (133, 56), (200, 60), (161, 49)] {
        for &id in WINDOW_IDS {
            let mut app = app_for(id).expect(id);
            let grid = render_grid(&mut app, width, height);
            let r = app.marks.win.expect(id);
            let at = format!("{id} at {width}x{height}");
            let (left, right) = (r.x, width - r.right());
            assert!(left.abs_diff(right) <= 1, "{at}: margins {left} / {right}");
            // Between the top line (row 1) and the input box (row height - 6).
            let (above, below) = (r.y - 2, height - 6 - r.bottom());
            assert!(above.abs_diff(below) <= 1, "{at}: {above} above, {below} below");
            let top = &grid[usize::from(r.y)];
            assert_eq!(top[usize::from(r.x)], "┌", "{at}");
            assert_eq!(top[usize::from(r.right() - 1)], "┐", "{at}");
        }
    }
}
