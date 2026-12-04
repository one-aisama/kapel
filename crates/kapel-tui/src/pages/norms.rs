//! The Norms page of a project: its setting groups, each opened in place into its settings (R-143, R-144).

use crate::app::App;
use crate::data::norms::{Setting, SettingGroup};
use crate::draw::rows::{Kind, Row, c, cs, item, text};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The name of a group, the number of its settings and how many are not at the default.
fn group_row(group: &SettingGroup) -> Row {
    let total = group.settings.len().to_string();
    let changed = group.settings.iter().filter(|s| !s.is_default).count().to_string();
    let counts = fill("card.norms_counts", &[("total", &total), ("changed", &changed)]);
    item(vec![cs(&group.name, theme::bright()), cs(counts, theme::text())])
}

/// A setting with its value, then where the value is from and the norm and clause it belongs to.
fn setting_rows(setting: &Setting) -> Vec<Row> {
    let value = cs(&setting.value, theme::bright());
    let origin = match &setting.change {
        Some(change) if !setting.is_default => fill(
            "card.norms_changed",
            &[("who", &change.who), ("when", &change.when), ("why", &change.why)],
        ),
        _ => t("card.norms_default"),
    };
    let mut rows = vec![item(vec![c(&setting.name), value]).pre("  "), text(origin)];
    let parts = [&setting.norm, &setting.clause];
    let norm: Vec<&str> = parts.into_iter().flatten().map(String::as_str).collect();
    if !norm.is_empty() {
        rows.push(text(norm.join(" · ")));
    }
    rows
}

/// Every row of the page; a group row comes with the name of its group.
fn shown(app: &App, win: &Win) -> Vec<(Option<String>, Row)> {
    let Page::Norms(project) = &win.page else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for group in app.source.setting_groups(project) {
        rows.push((Some(group.name.clone()), group_row(&group)));
        if win.open.contains(&group.name) {
            rows.extend(group.settings.iter().flat_map(setting_rows).map(|row| (None, row)));
        }
    }
    rows
}

/// The page.
pub struct Norms;

impl PageImpl for Norms {
    fn crumb(&self, _app: &App, win: &Win, _top: bool) -> String {
        let Page::Norms(project) = &win.page else {
            return String::new();
        };
        fill("card.norms_crumb", &[("project", project)])
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let mut rows: Vec<Row> = shown(app, win).into_iter().map(|(_, row)| row).collect();
        if rows.is_empty() {
            rows.push(text(t("card.norms_none")));
        }
        View {
            rows,
            hints: hints(&[
                ("↑↓", &t("card.hint_select")),
                ("Enter", &t("card.norms_hint_open")),
                ("Esc", &t("card.hint_back")),
            ]),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let items = shown(app, win).into_iter();
        let selected = items.filter(|(_, row)| row.kind == Kind::Item).nth(win.sel);
        if let Some((Some(group), _)) = selected
            && let Some(top) = app.win_mut()
            && !top.open.remove(&group)
        {
            top.open.insert(group);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, render_text, sample_app};
    use crate::source::Offline;
    use ratatui::crossterm::event::KeyCode;

    fn page(mut app: App) -> App {
        app.go(Page::Norms("shop-bot".to_owned()));
        app
    }

    /// The cells of every row of the top window, joined.
    fn lines(app: &App) -> Vec<String> {
        let view = app.win().map(|w| Norms.view(app, w)).unwrap_or_default();
        let cells = |r: Row| r.cells.into_iter().map(|c| c.text).collect::<Vec<_>>();
        view.rows.into_iter().map(|r| cells(r).join("|")).collect()
    }

    fn group(name: &str, total: &str, changed: &str) -> String {
        let counts = fill("card.norms_counts", &[("total", total), ("changed", changed)]);
        format!("{name}|{counts}")
    }

    #[test]
    fn one_row_per_group_with_its_counts() {
        let mut app = page(sample_app());
        assert_eq!(lines(&app), [group("Quality", "2", "1"), group("Security", "1", "0")]);
        let crumb = fill("card.norms_crumb", &[("project", "shop-bot")]);
        assert_eq!(app.title(), crumb);
        assert!(render_text(&mut app, 160, 48).contains("Security"));
    }

    #[test]
    fn enter_opens_a_group_in_place_and_closes_it_again() {
        let mut app = page(sample_app());
        press(&mut app, &[KeyCode::Enter]);
        let values = [("who", "owner"), ("when", "yesterday")];
        let why = ("why", "a prototype without tests yet");
        let changed = fill("card.norms_changed", &[values[0], values[1], why]);
        let open = [
            group("Quality", "2", "1"),
            "review before merge|on".to_owned(),
            t("card.norms_default"),
            "tests of a change|off".to_owned(),
            changed,
            group("Security", "1", "0"),
        ];
        assert_eq!(lines(&app), open);
        // A setting row opens nothing.
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert_eq!(lines(&app), open);
        press(&mut app, &[KeyCode::Up, KeyCode::Enter]);
        assert_eq!(lines(&app).len(), 2);
    }

    #[test]
    fn a_setting_of_a_norm_shows_its_norm_and_clause() {
        let mut app = page(sample_app());
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        let norm = "Secure development · secrets stay out of the code";
        assert_eq!(
            lines(&app)[2..],
            ["secret scan|on".to_owned(), t("card.norms_default"), norm.to_owned()]
        );
    }

    #[test]
    fn a_project_without_settings_says_so() {
        let mut app = page(App::new(Box::new(Offline)));
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(lines(&app), [t("card.norms_none")]);
    }
}
