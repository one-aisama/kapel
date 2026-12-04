//! The Norms page of a project: its setting groups, each opened in place into its settings (R-143, R-144).

use crate::app::{App, Edit, EditKind};
use crate::data::norms::{NormsSource, Setting, SettingGroup};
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

/// What Enter on a row works on.
enum Target {
    Group(String),
    Setting(Box<Setting>),
}

/// Marks the entry of the open set that holds the setting being changed and its new value.
const PENDING: char = '\n';

/// Keeps the setting being changed and its new value in the window while the owner types.
fn pend(app: &mut App, name: &str, value: &str) {
    if let Some(top) = app.win_mut() {
        top.open.retain(|entry| !entry.starts_with(PENDING));
        top.open.insert(format!("{PENDING}{name}{PENDING}{value}"));
    }
}

fn pending(win: &Win) -> Option<(&str, &str)> {
    let mut entries = win.open.iter();
    entries.find_map(|entry| entry.strip_prefix(PENDING)?.split_once(PENDING))
}

/// Starts an empty text entry under the label with this key.
fn ask(app: &mut App, kind: EditKind, label: &str) {
    app.edit = Some(Edit {
        kind,
        label: label.to_owned(),
        text: String::new(),
    });
}

/// Takes the choice after the value and asks why; a setting without choices asks the value first.
fn pick(app: &mut App, setting: &Setting) {
    let at = setting.choices.iter().position(|choice| *choice == setting.value);
    let next = at.map_or(0, |at| (at + 1) % setting.choices.len());
    if let Some(value) = setting.choices.get(next) {
        pend(app, &setting.name, value);
        ask(app, EditKind::Remark, "card.norms_reason_entry");
    } else {
        pend(app, &setting.name, "");
        ask(app, EditKind::Override, "card.norms_value_entry");
    }
}

/// Every row of the page; a row that Enter works on comes with its target.
fn shown(app: &App, win: &Win) -> Vec<(Option<Target>, Row)> {
    let Page::Norms(project) = &win.page else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for group in app.source.setting_groups(project) {
        rows.push((Some(Target::Group(group.name.clone())), group_row(&group)));
        if !win.open.contains(&group.name) {
            continue;
        }
        for setting in &group.settings {
            rows.extend(setting_rows(setting).into_iter().map(|row| {
                let target = (row.kind == Kind::Item).then(|| Target::Setting(Box::new(setting.clone())));
                (target, row)
            }));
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
        let new = pending(win).filter(|(_, value)| app.edit.is_some() && !value.is_empty());
        if let Some((name, value)) = new {
            rows.insert(0, text(format!("{name} → {value}")));
        }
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
        match selected.and_then(|(target, _)| target) {
            Some(Target::Group(group)) => {
                if let Some(top) = app.win_mut()
                    && !top.open.remove(&group)
                {
                    top.open.insert(group);
                }
            }
            Some(Target::Setting(setting)) => pick(app, &setting),
            None => {}
        }
    }

    fn commit_edit(&self, app: &mut App, win: &Win, kind: EditKind, text: &str) {
        let (Page::Norms(project), Some((name, value))) = (&win.page, pending(win)) else {
            return;
        };
        let text = text.trim();
        match kind {
            EditKind::Override if !text.is_empty() => {
                pend(app, name, text);
                ask(app, EditKind::Remark, "card.norms_reason_entry");
            }
            EditKind::Remark => match NormsSource::set_setting(&mut *app.source, project, name, value, text) {
                Ok(()) => app.say(fill("card.norms_set", &[("name", name), ("value", value)])),
                Err(_) => app.say(t("card.norms_refused")),
            },
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;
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
        // A setting row opens nothing; its change is left with Esc.
        press(&mut app, &[KeyCode::Down, KeyCode::Enter, KeyCode::Esc]);
        assert_eq!(lines(&app), open);
        press(&mut app, &[KeyCode::Up, KeyCode::Enter]);
        assert_eq!(lines(&app).len(), 2);
    }

    /// Types the text into the entry and confirms it.
    fn typed(app: &mut App, text: &str) {
        press(app, &text.chars().map(KeyCode::Char).collect::<Vec<_>>());
        press(app, &[KeyCode::Enter]);
    }

    #[test]
    fn a_setting_takes_the_next_choice_with_a_reason() {
        let mut app = page(sample_app());
        press(&mut app, &[KeyCode::Enter, KeyCode::Down, KeyCode::Enter]);
        assert_eq!(lines(&app)[0], "review before merge → off");
        typed(&mut app, "slow");
        let said = fill("card.norms_set", &[("name", "review before merge"), ("value", "off")]);
        assert_eq!(app.toast, Some(said));
        assert_eq!(lines(&app)[1], "review before merge|off");
        // Without a reason the source refuses.
        press(&mut app, &[KeyCode::Enter]);
        typed(&mut app, " ");
        assert_eq!(app.toast, Some(t("card.norms_refused")));
        assert_eq!(lines(&app)[1], "review before merge|off");
    }

    #[test]
    fn a_setting_without_choices_takes_the_typed_value_then_a_reason() {
        let mut sample = Sample::default();
        sample.norms.groups[0].settings[0].choices.clear();
        let mut app = page(App::new(Box::new(sample)));
        press(&mut app, &[KeyCode::Enter, KeyCode::Down, KeyCode::Enter]);
        typed(&mut app, "12");
        typed(&mut app, "more");
        assert_eq!(lines(&app)[1], "review before merge|12");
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
