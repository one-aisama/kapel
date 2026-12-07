//! The Norms page of a project: its setting groups, opened in place, and the norms with their marks (R-143, R-144).

use crate::app::{App, Edit, EditKind};
use crate::data::norms::{HolderKind, Mark, Norm, NormsSource, Setting, SettingGroup};
use crate::draw::rows::{Kind, Row, blank, c, cs, head, item, kv_styled, text, text_cells};
use crate::draw::view::{View, hints};
use crate::pages::{Page, PageImpl, Win};
use crate::text::{fill, t};
use crate::theme;

/// The name of a group with the counts of its settings, changed ones and clauses held by checks or off.
fn group_row(group: &SettingGroup) -> Row {
    let total = group.settings.len().to_string();
    let changed = group.settings.iter().filter(|s| !s.is_default).count().to_string();
    let (held, off) = (group.held_by_checks.to_string(), group.switched_off.to_string());
    let values = [
        ("total", &*total),
        ("changed", &*changed),
        ("held", &*held),
        ("off", &*off),
    ];
    let counts = fill("card.norms_counts", &values);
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

/// What holds a clause, or its mark when nothing does.
fn mark_text(mark: &Mark) -> String {
    match mark {
        Mark::Held(holders) => {
            let holder = |(kind, name): &(HolderKind, String)| {
                let key = match kind {
                    HolderKind::Check => "card.norms_by_check",
                    HolderKind::Guard => "card.norms_by_guard",
                    HolderKind::Rule => "card.norms_by_rule",
                };
                fill(key, &[("name", name)])
            };
            holders.iter().map(holder).collect::<Vec<_>>().join(", ")
        }
        Mark::Off(reason) => fill("card.norms_off", &[("reason", reason)]),
        Mark::TextOnly => t("card.norms_text_only"),
        Mark::Gap => t("card.norms_gap"),
    }
}

/// Each norm with its version, then every clause with its mark; nothing without norms.
fn norm_rows(norms: &[Norm]) -> Vec<Row> {
    let mut rows = Vec::new();
    if !norms.is_empty() {
        rows.extend([blank(), head(t("card.norms_head"))]);
    }
    for norm in norms {
        let values = [("name", norm.name.as_str()), ("version", norm.version.as_str())];
        rows.push(text_cells(vec![cs(
            fill("card.norms_version", &values),
            theme::bright(),
        )]));
        let clause = |(title, mark): &(String, Mark)| kv_styled(title, mark_text(mark), theme::text()).pre("  ");
        rows.extend(norm.clauses.iter().map(clause));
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
    let norms = norm_rows(&app.source.norms(project));
    rows.extend(norms.into_iter().map(|row| (None, row)));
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
    use crate::text::{Lang, set_lang};
    use ratatui::crossterm::event::KeyCode;

    fn page(mut app: App) -> App {
        app.go(Page::Norms("shop-bot".to_owned()));
        app
    }

    fn rows(app: &App) -> Vec<Row> {
        app.win().map(|w| Norms.view(app, w)).unwrap_or_default().rows
    }

    fn joined(row: &Row) -> String {
        row.cells.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join("|")
    }

    /// The cells of every row above the norms, joined.
    fn lines(app: &App) -> Vec<String> {
        let rows = rows(app);
        let groups = rows.iter().take_while(|r| r.kind != Kind::Blank);
        groups.map(joined).collect()
    }

    fn group(name: &str, total: &str, changed: &str, held: &str, off: &str) -> String {
        let values = [("total", total), ("changed", changed), ("held", held), ("off", off)];
        let counts = fill("card.norms_counts", &values);
        format!("{name}|{counts}")
    }

    #[test]
    fn one_row_per_group_with_its_counts() {
        let mut app = page(sample_app());
        assert_eq!(
            lines(&app),
            [
                group("Quality", "2", "1", "0", "1"),
                group("Security", "1", "0", "1", "0")
            ]
        );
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
            group("Quality", "2", "1", "0", "1"),
            "review before merge|on".to_owned(),
            t("card.norms_default"),
            "tests of a change|off".to_owned(),
            changed,
            group("Security", "1", "0", "1", "0"),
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
    fn each_norm_shows_its_version_and_every_clause_with_its_mark() {
        let mut sample = Sample::default();
        let held = [(HolderKind::Guard, "paths"), (HolderKind::Rule, "style")];
        let held = held.map(|(kind, name)| (kind, name.to_owned())).into();
        let clauses = &mut sample.norms.norms[1].clauses;
        clauses.push(("shared".to_owned(), Mark::Held(held)));
        clauses.push(("coverage".to_owned(), Mark::Gap));
        let app = page(App::new(Box::new(sample)));
        let version = |name, version| fill("card.norms_version", &[("name", name), ("version", version)]);
        let by = |key, name| fill(key, &[("name", name)]);
        let off = fill("card.norms_off", &[("reason", "a prototype without tests yet")]);
        let shared = [by("card.norms_by_guard", "paths"), by("card.norms_by_rule", "style")];
        let expected = [
            String::new(),
            t("card.norms_head"),
            version("Secure development", "1.1"),
            format!(
                "secrets stay out of the code|{}",
                by("card.norms_by_check", "secret scan")
            ),
            version("Testing", "2.0"),
            format!("a change has tests|{off}"),
            format!("tests are readable|{}", t("card.norms_text_only")),
            format!("shared|{}", shared.join(", ")),
            format!("coverage|{}", t("card.norms_gap")),
        ];
        let below: Vec<String> = rows(&app).iter().skip(lines(&app).len()).map(joined).collect();
        assert_eq!(below, expected);
    }

    #[test]
    fn the_enter_hint_says_that_a_reason_is_asked() {
        for lang in [Lang::Ru, Lang::En] {
            set_lang(lang);
            let hint = t("card.norms_hint_open");
            // The start of the word on the reason entry, which each language declines its own way.
            let entry = t("card.norms_reason_entry").to_lowercase();
            let stem: String = entry.chars().take(5).collect();
            assert!(hint.contains(&stem));
            assert!(render_text(&mut page(sample_app()), 80, 24).contains(&hint));
        }
    }

    #[test]
    fn a_project_without_settings_says_so() {
        let mut app = page(App::new(Box::new(Offline)));
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(lines(&app), [t("card.norms_none")]);
    }
}
