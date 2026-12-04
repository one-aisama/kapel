//! Key and mouse paths, and the words of the visible texts over every shot (R-121, R-124, R-126).

use kapel_tui::app::App;
use kapel_tui::draw::hit::Hit;
use kapel_tui::pages::Page;
use kapel_tui::shot::{click, ctrl, press, render_grid, sample_app};
use kapel_tui::shotlist::{IDS, app_for};
use kapel_tui::text::{Lang, list, set_lang};
use ratatui::crossterm::event::KeyCode::{Down, Enter, Esc, Right};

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

/// The home screen over the sample source.
fn home() -> App {
    let mut app = sample_app();
    ctrl(&mut app, 'k');
    app
}

/// The page and the tab of the top window.
fn top(app: &App) -> Option<(Page, usize)> {
    app.win().map(|w| (w.page.clone(), w.tab))
}

/// Draws a frame, then clicks a place of it, which must be drawn.
fn tap(app: &mut App, hit: Hit) {
    render_grid(app, WIDTH, HEIGHT);
    assert!(click(app, hit), "{hit:?} is not drawn");
}

#[test]
fn keys_lead_from_home_to_the_structure_tab_and_back() {
    let mut app = home();
    let card = Page::Project("shop-bot".to_owned());
    press(&mut app, &[Enter]);
    assert_eq!(top(&app), Some((Page::Projects, 0)));
    press(&mut app, &[Enter]);
    assert_eq!(top(&app), Some((card.clone(), 0)));
    press(&mut app, &[Right, Right]);
    assert_eq!(top(&app), Some((card.clone(), 2)));
    // Down to a row of the tree, Enter opens its details one level below, Esc leaves them.
    press(&mut app, &[Down, Down, Down, Down, Down, Down, Enter]);
    assert_eq!(app.stack.len(), 3);
    press(&mut app, &[Esc]);
    assert_eq!(top(&app), Some((card, 2)));
    press(&mut app, &[Esc]);
    assert_eq!(top(&app), Some((Page::Projects, 0)));
    press(&mut app, &[Esc]);
    assert!(app.home && app.win().is_none());
}

#[test]
fn clicks_lead_through_a_project_and_the_notifications_to_the_menu() {
    let mut app = home();
    let card = Page::Project("shop-bot".to_owned());
    tap(&mut app, Hit::HomeRow(0));
    assert_eq!(top(&app), Some((Page::Projects, 0)));
    tap(&mut app, Hit::Row(0));
    assert_eq!(top(&app), Some((card.clone(), 0)));
    tap(&mut app, Hit::Tab(3));
    assert_eq!(top(&app), Some((card, 3)));
    tap(&mut app, Hit::Close);
    assert_eq!(top(&app), Some((Page::Projects, 0)));
    tap(&mut app, Hit::Close);
    assert!(app.home && app.win().is_none());
    tap(&mut app, Hit::Notices);
    assert_eq!(top(&app), Some((Page::Notices, 0)));
    let waiting = app.source.notices().len();
    tap(&mut app, Hit::Answer(1, 'y'));
    assert_eq!(top(&app), Some((Page::Notices, 0)));
    assert_eq!(app.source.notices().len(), waiting - 1);
    tap(&mut app, Hit::Menu);
    assert!(app.home && app.win().is_none());
}
