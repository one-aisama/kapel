//! Words of the visible texts over every shot, in both languages (R-124, R-126).

use kapel_tui::shot::render_grid;
use kapel_tui::shotlist::{IDS, app_for};
use kapel_tui::text::{Lang, list, set_lang};

const WIDTH: u16 = 160;
const HEIGHT: u16 = 48;

/// The shots whose window shows sessions as a tree.
const TREES: &[&str] = &["switch", "sessions", "peek", "project-sessions"];

/// The words of the list in the current language; an empty list would check nothing.
fn words(key: &str) -> Vec<String> {
    let words = list(key);
    assert!(!words.is_empty(), "{key} holds no words");
    words
}

#[test]
fn no_shot_addresses_the_owner_or_holds_an_old_name() {
    for lang in [Lang::Ru, Lang::En] {
        set_lang(lang);
        let (address, old) = (words("common.words_address"), words("common.words_old"));
        for &id in IDS {
            let mut app = app_for(id).expect(id);
            let grid = render_grid(&mut app, WIDTH, HEIGHT);
            let text: Vec<String> = grid.iter().map(|row| row.concat()).collect();
            let text = text.join("\n");
            let low = text.to_lowercase();
            for word in &address {
                assert!(!low.contains(word.as_str()), "{id} {lang:?} addresses: {word}\n{text}");
            }
            for name in &old {
                assert!(!text.contains(name.as_str()), "{id} {lang:?} old name: {name}\n{text}");
            }
        }
    }
}

#[test]
fn no_session_tree_shows_a_role_word() {
    for lang in [Lang::Ru, Lang::En] {
        set_lang(lang);
        let roles = words("common.words_role");
        for &id in TREES {
            let mut app = app_for(id).expect(id);
            let grid = render_grid(&mut app, WIDTH, HEIGHT);
            // The window alone: the work area behind it is not a tree.
            let window = app.marks.win.expect(id);
            let rows = &grid[usize::from(window.y)..usize::from(window.bottom())];
            let columns = usize::from(window.x)..usize::from(window.right());
            let text: Vec<String> = rows.iter().map(|row| row[columns.clone()].concat()).collect();
            let text = text.join("\n");
            assert!(text.contains("├─"), "{id} {lang:?} shows no tree\n{text}");
            let low = text.to_lowercase();
            for word in &roles {
                assert!(!low.contains(word.as_str()), "{id} {lang:?} role word: {word}\n{text}");
            }
        }
    }
}
