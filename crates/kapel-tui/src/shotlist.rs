//! The shot list of the template: every screen and window, reached over the sample source (R-120, R-121).

use crate::app::App;
use crate::shot::{ctrl, press, sample_app, typed};
use ratatui::crossterm::event::KeyCode::{self, Down, End, Enter, Esc, Right};

/// The id of a shot and the way to it from the work area.
type Shot = (&'static str, fn(&mut App));

/// The shots without a window, then those with one.
const SHOTS: &[Shot] = &[
    ("main", |a| ctrl(a, 'k')),
    ("work", |_| {}),
    ("new-project", |a| {
        // The next primary connection, then the create row.
        new_project(a);
        press(a, &[Down, Right, End, Enter]);
    }),
    ("system-change", |a| then(a, |a| card(a, 4, 0), "e")),
    ("slash", |a| typed(a, "/")),
    ("slash-filter", |a| typed(a, "/pro")),
    ("reply", |a| then_key(a, |a| typed(a, "Check an empty cart"), Enter)),
    ("answered", |a| typed(a, "1")),
    ("switch", |a| ctrl(a, 's')),
    ("sessions", |a| menu(a, 1)),
    ("peek", |a| then(a, |a| menu(a, 1), " ")),
    ("projects", |a| menu(a, 0)),
    ("project-state", |a| card(a, 0, 0)),
    ("project-sessions", |a| card(a, 0, 1)),
    ("project-structure", |a| card(a, 0, 2)),
    ("work-details", |a| {
        card(a, 0, 2);
        enter_row(a, 6);
    }),
    ("project-jobs", |a| card(a, 0, 3)),
    ("project-info", |a| card(a, 0, 4)),
    ("project-settings", |a| card(a, 0, 5)),
    ("system-picker", |a| then_key(a, |a| card(a, 0, 5), Enter)),
    ("confirm-archive", |a| then(a, |a| card(a, 0, 2), "a")),
    ("new-project-form", new_project),
    ("folder-browser", |a| {
        new_project(a);
        press(a, &[Down, Down, Down, Right]);
    }),
    ("new-project-extra", extras),
    ("processes", |a| menu(a, 2)),
    ("connect-devices", |a| menu(a, 3)),
    ("device", |a| card(a, 3, 0)),
    ("confirm-withdraw", |a| then(a, |a| card(a, 3, 0), "v")),
    ("device-new", device_new),
    ("device-check", device_check),
    ("connect-ide", |a| ide(a, 0)),
    ("ide", |a| then_key(a, |a| ide(a, 2), Enter)),
    ("ide-new", |a| then_key(a, |a| ide(a, 6), Enter)),
    ("systems", |a| menu(a, 4)),
    ("system", |a| card(a, 4, 0)),
    ("system-parts", |a| card(a, 4, 0)),
    ("system-history", |a| card(a, 4, 1)),
    ("system-sessions", |a| card(a, 4, 2)),
    ("notices", |a| ctrl(a, 'w')),
    ("settings", |a| menu(a, 5)),
    ("settings-light", |a| then_key(a, |a| menu(a, 5), Right)),
    ("help", |a| typed(a, "?")),
    ("quit", |a| menu(a, 6)),
    ("confirm-quit", |a| then_key(a, |a| menu(a, 6), Enter)),
];

/// The number of the shots without a window.
const SCREENS: usize = 8;

/// The ids of all shots.
pub const IDS: &[&str] = &ids();

/// The ids of the shots that show a window.
pub const WINDOW_IDS: &[&str] = IDS.split_at(SCREENS).1;

const fn ids() -> [&'static str; SHOTS.len()] {
    let mut ids = [""; SHOTS.len()];
    let mut at = 0;
    while at < SHOTS.len() {
        ids[at] = SHOTS[at].0;
        at += 1;
    }
    ids
}

/// The app showing the shot with this id; none for an unknown one.
pub fn app_for(id: &str) -> Option<App> {
    let (_, way) = SHOTS.iter().find(|shot| shot.0 == id)?;
    let mut app = sample_app();
    way(&mut app);
    Some(app)
}

fn down(app: &mut App, rows: usize) {
    press(app, &vec![Down; rows]);
}

/// Opens the row this far under the first one.
fn enter_row(app: &mut App, row: usize) {
    down(app, row);
    press(app, &[Enter]);
}

/// Goes the way, then types the text.
fn then(app: &mut App, way: fn(&mut App), text: &str) {
    way(app);
    typed(app, text);
}

/// Goes the way, then presses the key.
fn then_key(app: &mut App, way: fn(&mut App), key: KeyCode) {
    way(app);
    press(app, &[key]);
}

/// Opens the item of the home menu at this place.
fn menu(app: &mut App, item: usize) {
    ctrl(app, 'k');
    enter_row(app, item);
}

/// Opens the first row of the page of a menu item and steps right to the tab.
fn card(app: &mut App, item: usize, tab: usize) {
    menu(app, item);
    press(app, &[Enter]);
    press(app, &vec![Right; tab]);
}

/// The IDE tab of the connect page, with the cursor on the row.
fn ide(app: &mut App, row: usize) {
    then_key(app, |a| menu(a, 3), Right);
    down(app, row);
}

/// The new project form, opened by the row after the projects, with the name typed.
fn new_project(app: &mut App) {
    menu(app, 0);
    press(app, &[End, Enter]);
    typed(app, "shop-admin");
}

/// The new project form with an additional connection and an additional device in a new folder.
fn extras(app: &mut App) {
    new_project(app);
    down(app, 4);
    press(app, &[Right, Enter, Esc, Down, Right, Enter]);
    // The row after the two folders of the device creates one.
    down(app, 2);
    press(app, &[Enter]);
    typed(app, "shop-admin");
    press(app, &[Enter, Down, Enter]);
}

/// The new device form, opened by the row after the devices, with the name typed.
fn device_new(app: &mut App) {
    menu(app, 3);
    press(app, &[End, Enter]);
    typed(app, "build-box");
}

/// The device form filled in and checked; the key keeps its default.
fn device_check(app: &mut App) {
    device_new(app);
    for text in ["build-box", "build", "", "~/kapel-work"] {
        press(app, &[Enter]);
        typed(app, text);
    }
    press(app, &[Enter, Enter]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::render_text;
    use crate::text::t;

    #[test]
    fn every_id_builds_and_the_window_ids_show_a_window() {
        for &id in IDS {
            let Some(mut app) = app_for(id) else {
                panic!("{id} does not build");
            };
            assert!(!render_text(&mut app, 160, 48).is_empty(), "{id}");
            let window = app.win().is_some() || app.help;
            assert_eq!(window, WINDOW_IDS.contains(&id), "{id}");
        }
        assert!(app_for("nowhere").is_none());
    }

    #[test]
    fn every_shot_renders_at_all_sizes() {
        for (width, height) in [(80, 24), (60, 20), (40, 10), (100, 30), (200, 60)] {
            for &id in IDS {
                // Shown only when the test fails: the last line names a shot that panicked.
                println!("{id} {width}x{height}");
                let mut app = app_for(id).expect(id);
                let text = render_text(&mut app, width, height);
                // Under 60x20 the screen is the message alone, without a top line.
                if width < 60 || height < 20 {
                    assert_eq!(text.trim_end(), t("common.too_small"), "{id}");
                    continue;
                }
                let top = text.lines().nth(1).unwrap_or_default();
                assert!(top.contains(&t("shell.notices")), "{id}: {top}");
                assert!(top.ends_with(&t("shell.menu")), "{id}: {top}");
            }
        }
    }
}
