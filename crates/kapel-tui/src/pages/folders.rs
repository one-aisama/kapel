//! The folder browser of the new project: the folders of the target device (R-142).

use crate::app::{App, Edit, EditKind};
use crate::data::Refusal;
use crate::draw::rows::{Row, blank, c, cs, item, text, text_cells};
use crate::draw::view::{View, hints};
use crate::pages::newproject::NewProjectDraft;
use crate::pages::{FolderTarget, Page, PageImpl, Win};
use crate::source::Source;
use crate::text::{fill, t};
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

/// The home folder of a device, the top of the browser.
const HOME: &str = "~";
/// The mark in the filter of a window that has left its starting folder. A new window has none,
/// so every opening starts at the current choice again.
const MOVED: usize = 1;

/// The folder the browser shows once it has moved.
#[derive(Default)]
pub struct Browse {
    pub dir: String,
}

/// The device of the target and the folder chosen for it, by default the work folder.
fn choice(app: &App, target: &FolderTarget) -> (String, String) {
    let draft = &app.pages.new_project;
    match target {
        FolderTarget::Main => (draft.device_name(app.source.as_ref()), draft.folder_path()),
        FolderTarget::Existing => {
            let draft = &app.pages.add_existing;
            (draft.device_name(app.source.as_ref()), draft.existing_folder())
        }
        // A device is browsed before it is added, so its choice is still the work folder.
        FolderTarget::Extra(device) => (device.clone(), NewProjectDraft::default().folder_path()),
    }
}

/// The folder one level up; the home folder is the top.
fn parent(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((up, _)) if !up.is_empty() => up,
        _ => HOME,
    }
}

/// The path itself if it is there on the device, otherwise its nearest parent that is.
fn existing(source: &dyn Source, device: &str, mut path: &str) -> String {
    while path != HOME && !source.folder_exists(device, path) {
        path = parent(path);
    }
    path.to_owned()
}

/// The device and the folder the window shows.
fn place(app: &App, win: &Win) -> Option<(String, String)> {
    let Page::Folders(target) = &win.page else {
        return None;
    };
    let (device, chosen) = choice(app, target);
    let dir = if win.filter == MOVED {
        app.pages.folders.dir.clone()
    } else {
        existing(app.source.as_ref(), &device, &chosen)
    };
    Some((device, dir))
}

/// Moves the window to the folder, with the selection on its first row.
fn go(app: &mut App, dir: String) {
    app.pages.folders.dir = dir;
    if let Some(w) = app.win_mut() {
        w.filter = MOVED;
        w.sel = 0;
    }
}

/// The device and the folder, one selectable row per sub-folder, then the new folder and choose rows.
fn folder_rows(device: &str, dir: &str, names: &[String]) -> Vec<Row> {
    let at = vec![cs(format!("{device} "), theme::dim()), cs(dir, theme::bright())];
    let mut rows = vec![text_cells(at), blank()];
    if names.is_empty() {
        rows.push(text(t("newproject.folders_none")));
    }
    rows.extend(names.iter().map(|name| item(vec![c(format!("{name}/"))])));
    rows.push(blank());
    rows.push(item(vec![cs(t("newproject.folders_new"), theme::bright())]));
    let choose = cs(t("newproject.folders_choose"), theme::bold());
    rows.push(item(vec![choose, cs(dir, theme::bright())]));
    rows
}

/// Creates the folder in `dir` and goes into it; one that is already there is only entered.
fn create(app: &mut App, device: &str, dir: &str, name: &str) {
    if name.is_empty() || name.contains('/') {
        return app.say(t("newproject.folders_bad_name"));
    }
    match app.source.create_folder(device, dir, name) {
        Ok(path) => {
            app.say(fill("newproject.folders_created", &[("path", &path)]));
            go(app, path);
        }
        Err(Refusal::Already) => go(app, format!("{dir}/{name}")),
        Err(Refusal::Invalid) => app.say(t("newproject.folders_bad_name")),
        Err(_) => app.say(t("newproject.folders_refused")),
    }
}

/// Closes the browser with the folder; an extra device is added with it and its picker closes too.
fn pick(app: &mut App, target: &FolderTarget, device: &str, dir: String) {
    let said = fill("newproject.folders_chosen", &[("device", device), ("path", &dir)]);
    app.back();
    match target {
        FolderTarget::Main => app.pages.new_project.folder = Some(dir),
        FolderTarget::Existing => app.pages.add_existing.folder = Some(dir),
        FolderTarget::Extra(device) => {
            app.pages.new_project.extra.push((device.clone(), dir));
            app.back();
        }
    }
    app.say(said);
}

/// The page.
pub struct Folders;

impl PageImpl for Folders {
    fn crumb(&self, app: &App, win: &Win, _top: bool) -> String {
        let device = place(app, win).map(|(device, _)| device);
        device.map_or_else(String::new, |device| {
            fill("newproject.folders_crumb", &[("device", &device)])
        })
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let Some((device, dir)) = place(app, win) else {
            return View::default();
        };
        let (choose, open) = (t("newproject.hint_choose"), t("newproject.hint_open"));
        let (up, back) = (t("newproject.hint_up"), t("newproject.hint_back"));
        let pairs = [
            ("↑↓", &*choose),
            ("Enter", &*open),
            ("Backspace", &*up),
            ("Esc", &*back),
        ];
        View {
            rows: folder_rows(&device, &dir, &app.source.folders(&device, &dir)),
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Some((device, dir)) = place(app, win) else {
            return;
        };
        let names = app.source.folders(&device, &dir);
        if let Some(name) = names.get(win.sel) {
            go(app, format!("{dir}/{name}"));
        } else if win.sel == names.len() {
            // The row after the sub-folders is the new folder row, the choose row follows it.
            app.edit = Some(Edit {
                kind: EditKind::NewFolder,
                label: "newproject.folders_new_label".to_owned(),
                text: String::new(),
            });
        } else if let Page::Folders(target) = &win.page {
            pick(app, target, &device, dir);
        }
    }

    fn commit_edit(&self, app: &mut App, win: &Win, kind: EditKind, text: &str) {
        if kind == EditKind::NewFolder
            && let Some((device, dir)) = place(app, win)
        {
            create(app, &device, &dir, text.trim());
        }
    }

    fn form_key(&self, app: &mut App, win: &Win, key: KeyEvent) -> bool {
        if key.code != KeyCode::Backspace {
            return false;
        }
        if let Some((_, dir)) = place(app, win)
            && dir != HOME
        {
            go(app, parent(&dir).to_owned());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shot::{press, render_text, sample_app, typed};

    fn shown(app: &App) -> Option<(String, String)> {
        place(app, app.win()?)
    }

    fn at(device: &str, dir: &str) -> Option<(String, String)> {
        Some((device.to_owned(), dir.to_owned()))
    }

    #[test]
    fn enter_goes_in_and_backspace_goes_up() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        typed(&mut app, "sample-app");
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down, KeyCode::Right]);
        assert_eq!(shown(&app), at("desk-linux", "~/work"));
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        assert_eq!(shown(&app), at("desk-linux", "~/work/shop-bot"));
        let empty = render_text(&mut app, 160, 48);
        assert!(empty.contains(&t("newproject.folders_none")), "{empty}");
        press(&mut app, &[KeyCode::Backspace, KeyCode::Backspace]);
        assert_eq!(shown(&app), at("desk-linux", "~"));
        press(&mut app, &[KeyCode::Backspace]);
        assert_eq!(shown(&app), at("desk-linux", "~"));
        let home = render_text(&mut app, 160, 48);
        assert!(home.contains("work/") && home.contains("Downloads/"), "{home}");
        let title = fill("newproject.folders_crumb", &[("device", "desk-linux")]);
        assert!(home.contains(&title), "{home}");
    }

    #[test]
    fn opening_starts_at_the_choice_or_its_nearest_existing_parent() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        app.pages.new_project.folder = Some("~/projects/old-site".to_owned());
        app.open(Page::Folders(FolderTarget::Main));
        assert_eq!(shown(&app), at("desk-linux", "~/projects/old-site"));
        // A reopened browser forgets where it has been.
        press(&mut app, &[KeyCode::Backspace, KeyCode::Esc]);
        app.pages.new_project.folder = Some("~/work/kapel/new/deeper".to_owned());
        app.open(Page::Folders(FolderTarget::Main));
        assert_eq!(shown(&app), at("desk-linux", "~/work/kapel"));
        app.open(Page::Folders(FolderTarget::Extra("console-linux".to_owned())));
        assert_eq!(shown(&app), at("console-linux", "~/work"));
    }

    #[test]
    fn a_new_folder_is_created_entered_and_chosen() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        app.open(Page::Folders(FolderTarget::Main));
        press(&mut app, &[KeyCode::Backspace]);
        let home = render_text(&mut app, 160, 48);
        assert!(home.contains(&t("newproject.folders_new")), "{home}");
        assert!(home.contains(&t("newproject.folders_choose")), "{home}");
        // The row before the last one is the new folder row.
        press(&mut app, &[KeyCode::End, KeyCode::Up, KeyCode::Enter]);
        typed(&mut app, "new/site");
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(shown(&app), at("desk-linux", "~"));
        assert_eq!(app.toast, Some(t("newproject.folders_bad_name")));
        assert!(!app.source.folder_exists("desk-linux", "~/new/site"));
        press(&mut app, &[KeyCode::Enter]);
        typed(&mut app, "new-site");
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(shown(&app), at("desk-linux", "~/new-site"));
        assert!(app.source.folder_exists("desk-linux", "~/new-site"));
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewProject));
        assert_eq!(app.pages.new_project.folder_path(), "~/new-site");
    }

    #[test]
    fn choosing_for_an_extra_device_adds_it_and_returns_to_the_form() {
        let mut app = sample_app();
        app.go(Page::NewProject);
        app.open(Page::PickDevices);
        app.open(Page::Folders(FolderTarget::Extra("console-linux".to_owned())));
        press(&mut app, &[KeyCode::End, KeyCode::Enter]);
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::NewProject));
        let added = ("console-linux".to_owned(), "~/work".to_owned());
        assert_eq!(app.pages.new_project.extra, [added]);
        assert!(app.pages.new_project.folder.is_none());
    }
}
