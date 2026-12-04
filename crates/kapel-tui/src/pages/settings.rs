//! The settings page: the look section, then the settings of the source (R-120, R-121, R-125).

use crate::app::App;
use crate::data::settings::{SettingRow, SettingsSource};
use crate::draw::rows::{Row, blank, c, cs, head, item};
use crate::draw::view::{View, hints};
use crate::pages::{PageImpl, Win};
use crate::text::{Lang, lang, set_lang, t};
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// The number of rows of the look section that can be selected; the rows of the source follow them.
const LOOK_ROWS: usize = 2;

/// A row with a label and the value to choose.
fn choice(label: &str, value: String) -> Row {
    item(vec![c(t(label)), cs(format!("‹ {value} ›"), theme::bright())])
}

/// The index one step forward or back, round the ends of `count` choices.
fn turned(at: usize, count: usize, forward: bool) -> usize {
    let by = if forward { 1 } else { count - 1 };
    (at + by) % count
}

/// The settings of the source; the language row reads the language of the window, which `--lang`
/// may set apart from the saved one.
fn shown(app: &App) -> Vec<SettingRow> {
    let mut rows = app.source.settings();
    for row in rows.iter_mut().filter(|row| row.key == "language") {
        let id = match lang() {
            Lang::Ru => "ru",
            Lang::En => "en",
        };
        row.value = id.to_owned();
    }
    rows
}

/// Steps the value of the selected row round its choices; the next frame applies it.
fn step(app: &mut App, sel: usize, forward: bool) {
    match sel {
        0 => app.theme = turned(app.theme, theme::THEME_COUNT, forward),
        1 => app.bg = turned(app.bg, theme::BG_COUNT, forward),
        _ => step_source(app, sel - LOOK_ROWS, forward),
    }
}

/// Asks the source for the next or previous choice of its setting; a refusal is said.
fn step_source(app: &mut App, at: usize, forward: bool) {
    let Some(row) = shown(app).into_iter().nth(at) else {
        return;
    };
    let count = row.choices.len();
    if count == 0 {
        return;
    }
    let now = row.choices.iter().position(|choice| *choice == row.value);
    let next = turned(now.unwrap_or(0), count, forward);
    let Some(value) = row.choices.get(next) else {
        return;
    };
    match SettingsSource::set_setting(&mut *app.source, &row.key, value) {
        Ok(()) if row.key == "language" => set_lang(if value == "en" { Lang::En } else { Lang::Ru }),
        Ok(()) => {}
        Err(_) => app.say(t("settings.refused")),
    }
}

/// The page.
pub struct Settings;

impl PageImpl for Settings {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("settings.crumb")
    }

    fn view(&self, app: &App, _win: &Win) -> View {
        let mut rows = vec![
            head(t("settings.look")),
            choice("settings.theme", theme::name(app.theme)),
            choice("settings.bg", theme::bg_name(app.theme, app.bg)),
        ];
        let settings = shown(app);
        if !settings.is_empty() {
            rows.extend([blank(), head(t("settings.general"))]);
        }
        rows.extend(settings.into_iter().map(|row| {
            let value = t(&format!("settings.value_{}", row.value));
            choice(&format!("settings.key_{}", row.key), value)
        }));
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("settings.hint_select")),
                ("←→", &t("settings.hint_value")),
                ("Esc", &t("settings.hint_close")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        step(app, win.sel, true);
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        match key.code {
            KeyCode::Left => step(app, win.sel, false),
            KeyCode::Right => step(app, win.sel, true),
            _ => return false,
        }
        true
    }

    /// A click only selects the row.
    fn row_click(&self, _app: &mut App, _win: &Win, _row: usize) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::hit::Hit;
    use crate::pages::Page;
    use crate::sample::Sample;
    use crate::screen;
    use crate::shot::{click, press, render_text, sample_app};
    use crate::source::Offline;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    fn settings() -> App {
        let mut app = sample_app();
        app.go(Page::Settings);
        app
    }

    /// The background colour of cell 0,0 of a drawn frame.
    fn corner(app: &mut App) -> Color {
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| screen::draw(f, app)).expect("frame");
        terminal.backend().buffer()[(0, 0)].bg
    }

    #[test]
    fn the_background_changes_with_left_right_and_enter() {
        let mut app = settings();
        let first = corner(&mut app);
        press(&mut app, &[KeyCode::Down, KeyCode::Right]);
        let second = corner(&mut app);
        assert_ne!(second, first);
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(corner(&mut app), first);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(corner(&mut app), second);
        press(&mut app, &[KeyCode::Left, KeyCode::Left]);
        assert_eq!(app.bg, theme::BG_COUNT - 1);
    }

    #[test]
    fn the_theme_changes_the_background() {
        let mut app = settings();
        let dark = corner(&mut app);
        press(&mut app, &[KeyCode::Right]);
        assert_ne!(corner(&mut app), dark);
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(corner(&mut app), dark);
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(app.theme, theme::THEME_COUNT - 1);
    }

    #[test]
    fn a_click_only_selects_the_row() {
        let mut app = settings();
        corner(&mut app);
        assert!(click(&mut app, Hit::Row(1)));
        assert_eq!(app.win().map(|w| w.sel), Some(1));
        assert_eq!((app.theme, app.bg), (0, 0));
    }

    /// The values of the settings of the source.
    fn values(app: &App) -> Vec<String> {
        app.source.settings().into_iter().map(|r| r.value).collect()
    }

    #[test]
    fn the_settings_of_the_source_step_through_their_choices() {
        let mut app = settings();
        press(&mut app, &[KeyCode::End, KeyCode::Right]);
        assert_eq!(values(&app), ["ru", "off"]);
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(values(&app), ["ru", "on"]);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(values(&app), ["ru", "off"]);
        let shown = render_text(&mut app, 160, 48);
        for key in ["settings.general", "settings.key_notifications", "settings.value_off"] {
            assert_ne!(t(key), key);
            assert!(shown.contains(&t(key)), "{key}");
        }
        assert_eq!((app.theme, app.bg), (0, 0));
    }

    #[test]
    fn a_changed_language_changes_the_interface() {
        let mut app = settings();
        let russian = t("settings.look");
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Right]);
        assert_eq!(values(&app), ["en", "on"]);
        assert_ne!(t("settings.look"), russian);
        assert!(render_text(&mut app, 160, 48).contains(&t("settings.look")));
        press(&mut app, &[KeyCode::Left]);
        assert_eq!(t("settings.look"), russian);
    }

    #[test]
    fn the_language_row_reads_the_language_of_the_window() {
        let mut app = settings();
        assert_eq!(values(&app), ["ru", "on"]);
        // As `--lang en` does over a saved `ru`.
        set_lang(Lang::En);
        let page = render_text(&mut app, 160, 48);
        assert!(!page.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c)), "{page}");
        let row = page.lines().find(|line| line.contains(&t("settings.key_language")));
        assert!(row.is_some_and(|line| line.contains(&t("settings.value_en"))), "{page}");
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Right]);
        assert_eq!((lang(), values(&app)[0].as_str()), (Lang::Ru, "ru"));
        press(&mut app, &[KeyCode::Right]);
        assert_eq!((lang(), values(&app)[0].as_str()), (Lang::En, "en"));
    }

    #[test]
    fn a_refusal_is_said() {
        let mut sample = Sample::default();
        // The sample checks the value against the first row of the key, so the second one is refused.
        sample.settings.rows[1].key = "language".to_owned();
        let mut app = App::new(Box::new(sample));
        app.go(Page::Settings);
        press(&mut app, &[KeyCode::End, KeyCode::Right]);
        assert_eq!(app.toast, Some(t("settings.refused")));
        assert_eq!(values(&app), ["ru", "on"]);
    }

    #[test]
    fn without_settings_of_the_source_only_the_look_section_shows() {
        let mut app = App::new(Box::new(Offline));
        app.go(Page::Settings);
        let view = app.win().map(|w| Settings.view(&app, w)).unwrap_or_default();
        assert_eq!((view.rows.len(), view.nav_count()), (3, LOOK_ROWS));
    }
}
