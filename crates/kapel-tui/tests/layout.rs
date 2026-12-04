//! Layout over every window shot: state column, centred windows of one size, borders, hints (R-121, R-122).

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

#[test]
fn every_large_window_has_one_size() {
    for (width, height) in [(160, 48), (100, 30), (200, 60)] {
        let mut first = None;
        // The two quit windows are the small ones.
        for &id in WINDOW_IDS.iter().filter(|id| !id.contains("quit")) {
            let mut app = app_for(id).expect(id);
            render_grid(&mut app, width, height);
            let r = app.marks.win.expect(id);
            let one = *first.get_or_insert(r);
            assert_eq!(r, one, "{id} at {width}x{height}: a different size");
        }
        // About five eighths; a narrow terminal keeps at least 68 columns.
        let percent = u32::from(first.expect("a large window").width) * 100 / u32::from(width);
        assert!((60..=69).contains(&percent), "{percent}% of a {width} wide terminal");
    }
}

#[test]
fn content_never_touches_the_border() {
    for (width, height) in [(160, 48), (100, 30), (200, 60)] {
        for &id in WINDOW_IDS {
            let mut app = app_for(id).expect(id);
            let grid = render_grid(&mut app, width, height);
            let r = app.marks.win.expect(id);
            let at = format!("{id} at {width}x{height}");
            let (left, right) = (usize::from(r.x), usize::from(r.right() - 1));
            for y in r.y + 1..r.bottom() - 1 {
                let row = &grid[usize::from(y)];
                let edge = [left + 1, left + 2, right - 2, right - 1].map(|x| row[x].as_str());
                // A separator rule runs from border to border; any other row keeps two blanks.
                let clear = edge == [" "; 4] || edge == ["─"; 4];
                assert!(clear, "{at}, row {y}: {edge:?}");
            }
            // The title starts at the content column; the close mark ends at the last one.
            let (first, last) = app.marks.content.expect(id);
            let top = &grid[usize::from(r.y)];
            assert_eq!(top[usize::from(first - 1)], " ", "{at}");
            assert_ne!(top[usize::from(first)], "─", "{at}: no title at the content column");
            assert_eq!(top[usize::from(last)], "]", "{at}: the close mark ends elsewhere");
        }
    }
}

#[test]
fn window_hints_are_centred() {
    for (width, height) in [(160, 48), (100, 30), (200, 60), (161, 49)] {
        for &id in WINDOW_IDS {
            let mut app = app_for(id).expect(id);
            let grid = render_grid(&mut app, width, height);
            let r = app.marks.win.expect(id);
            let at = format!("{id} at {width}x{height}");
            let y = app.marks.hints_y.expect(&at);
            let row = &grid[usize::from(y)][usize::from(r.x + 1)..usize::from(r.right() - 1)];
            let left = row.iter().position(|c| c != " ").expect(&at);
            let right = row.iter().rev().position(|c| c != " ").expect(&at);
            assert!(left.abs_diff(right) <= 1, "{at}: hints {left} / {right}");
        }
    }
}
