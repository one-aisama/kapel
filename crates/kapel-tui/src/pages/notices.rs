//! The Notifications window: every item that waits for the owner, answered in place (R-124).

use crate::app::{App, Edit, EditKind};
use crate::data::Refusal;
use crate::data::notices::{Notice, NoticeKind, Target};
use crate::data::work::with_mark;
use crate::draw::rows::{Row, Table, c, cols, cs, item, keys, text, text_cells};
use crate::draw::view::{View, hints};
use crate::draw::widgets::{width, wrap};
use crate::pages::stallline::stall_line;
use crate::pages::{Page, PageImpl, Win};
use crate::screen::conversation::folded;
use crate::text::{fill, t};
use crate::theme;

/// Columns of a text row in the window of an 80 column screen, the narrowest to be read.
const TEXT_W: usize = 58;
/// Cap of the source column, and the empty cells between two columns.
const SOURCE_W: u16 = 24;
const GAP: usize = 3;

/// The page.
pub struct Notices;

impl PageImpl for Notices {
    fn crumb(&self, _app: &App, _win: &Win, _top: bool) -> String {
        t("notices.crumb")
    }

    fn view(&self, app: &App, win: &Win) -> View {
        let table = Table::new(&[SOURCE_W], &[], 14);
        let names = ["notices.col_source", "notices.col_text", "notices.col_kind"].map(t);
        let mut rows: Vec<Row> = app.source.stall().iter().map(|s| text(stall_line(s))).collect();
        rows.push(cols(&table, &names.each_ref().map(String::as_str)));
        let list = app.source.notices();
        *app.seen_notices.borrow_mut() = list.iter().map(|n| n.id.clone()).collect();
        let by_digit = list.get(win.sel).map(|n| n.kind.by_digit());
        let marking = list.get(win.sel).is_some_and(|n| app.source.marks(&n.id).is_some());
        if app.source.waiting() {
            rows.push(text(t("notices.waiting")));
        }
        if list.is_empty() {
            rows.push(text(t("notices.empty")));
        }
        let kinds: Vec<String> = list.iter().map(kind_word).collect();
        // The first line shares its row with the source and the kind, fitted to their longest.
        let sources = list.iter().map(|n| width(&n.source));
        let source_w = sources.chain([width(&names[0])]).max().unwrap_or(0);
        let kind_w = kinds.iter().chain([&names[2]]).map(|k| width(k)).max().unwrap_or(0);
        let taken = source_w.min(SOURCE_W) + kind_w;
        let label_w = TEXT_W.saturating_sub(usize::from(taken) + 2 * GAP);
        for (notice, kind) in list.into_iter().zip(kinds) {
            let marked = app.source.marks(&notice.id);
            let mut answers = answers(&notice);
            for (k, (_, word)) in answers.iter_mut().enumerate() {
                *word = with_mark(marked.as_deref(), k, word);
            }
            let mut lines = notice.text.lines();
            let title = lines.next().unwrap_or_default();
            let first = wrap(title, label_w).swap_remove(0);
            // What did not fit beside the source goes on below, over the whole width.
            let words = title.split_whitespace().skip(first.split_whitespace().count());
            let rest = words.collect::<Vec<_>>().join(" ");
            let cells = vec![cs(notice.source, theme::text()), cs(first, theme::bright()), c(kind)];
            rows.push(item(cells).t(&table));
            if !rest.is_empty() {
                let wrapped = wrap(&rest, TEXT_W).into_iter();
                rows.extend(wrapped.map(|line| text_cells(vec![cs(line, theme::bright())])));
            }
            rows.extend(lines.flat_map(|line| wrap(line, TEXT_W)).map(text));
            rows.extend(answer_rows(&answers));
            if marked.is_some() {
                rows.push(send_row());
            }
        }
        let [select, answer, yes, no, go, close] = [
            "notices.hint_select",
            "notices.hint_answer",
            "notices.yes",
            "notices.no",
            "notices.hint_go",
            "notices.hint_close",
        ]
        .map(t);
        let mut pairs = vec![("↑↓", &*select)];
        let [mark, send] = ["common.hint_mark", "common.send_marked"].map(t);
        match by_digit {
            Some(true) if marking => pairs.extend([("1–9", &*mark), ("s", &*send)]),
            Some(true) => pairs.push(("1–9", &*answer)),
            Some(false) => pairs.extend([("y", &*yes), ("n", &*no)]),
            None => {}
        }
        pairs.extend([("Enter", &*go), ("Esc", &*close)]);
        View {
            rows,
            hints: hints(&pairs),
            ..View::default()
        }
    }

    fn enter(&self, app: &mut App, win: &Win) {
        let Some(notice) = picked(app, win) else {
            return;
        };
        match notice.target {
            Target::Session(id) => app.open_session(&id),
            Target::Project(name) => app.project_page(&name, 0),
            Target::System(name) => {
                app.go(Page::Systems);
                app.open(Page::System(name));
            }
        }
    }

    /// Answers the selected item in the window: digits for a question, y or n for the others.
    fn action(&self, app: &mut App, win: &Win, key: char) {
        let Some(notice) = picked(app, win) else {
            return;
        };
        let by_digit = notice.kind.by_digit();
        let marked = app.source.marks(&notice.id);
        if key == 's'
            && let Some(marked) = &marked
        {
            return send_marked(app, &notice, marked);
        }
        let option = match key {
            '1'..='9' if by_digit => usize::from(key as u8 - b'1'),
            'y' | 'n' if !by_digit => usize::from(key == 'n'),
            'y' | 'n' => {
                let key = if notice.kind == NoticeKind::Usage {
                    "notices.need_digit_usage"
                } else {
                    "notices.need_digit"
                };
                return app.say(t(key));
            }
            '1'..='9' => return app.say(t("notices.need_yes_no")),
            _ => return,
        };
        // A question without options takes the owner's own word.
        let free = by_digit && notice.options.is_empty();
        let Some((_, word)) = answers(&notice).into_iter().nth(option) else {
            if !free {
                return app.say(t("notices.no_option"));
            }
            return open_entry(app, notice.id, "notices.word_entry");
        };
        // A no, or switching a check off, is recorded with the owner's reason.
        if reason_option(&notice) == Some(option) {
            let entry = if notice.id.starts_with("inbox/tool/") {
                "notices.reason_entry"
            } else {
                "notices.reason_entry_no"
            };
            return open_entry(app, notice.id, entry);
        }
        let result = app.source.answer_notice(&notice.id, option);
        if marked.is_none() || result.is_err() {
            report(app, &notice, &word, result);
        }
    }

    /// Sends the typed reason to the item that asked for it; a blank one sends nothing.
    fn commit_edit(&self, app: &mut App, win: &Win, _kind: EditKind, text: &str) {
        let reason = text.trim();
        let asked = app.source.notices().into_iter().find(|n| win.open.contains(&n.id));
        let Some(notice) = asked.filter(|_| !reason.is_empty()) else {
            return;
        };
        let free = notice.kind.by_digit() && notice.options.is_empty();
        let Some(option) = reason_option(&notice).or(free.then_some(0)) else {
            return;
        };
        let result = app.source.answer_with_reason(&notice.id, option, reason);
        let word = answers(&notice).into_iter().nth(option).map(|(_, word)| word);
        report(app, &notice, &word.unwrap_or_default(), result);
    }
}

/// The line of a multi-answer item that names its keys; a click on it sends.
fn send_row() -> Row {
    let words = format!("{}  ·  1–9 {}", t("common.send_marked"), t("common.hint_mark"));
    keys(&[("s".to_owned(), words)])
}

fn send_marked(app: &mut App, notice: &Notice, marked: &[usize]) {
    if marked.is_empty() {
        return app.say(t("common.need_mark"));
    }
    let numbers: Vec<String> = marked.iter().map(|k| (k + 1).to_string()).collect();
    let result = app.source.send_marked_notice(&notice.id);
    report(app, notice, &numbers.join(", "), result);
}

/// Opens the typed-word entry for an item.
fn open_entry(app: &mut App, id: String, label: &str) {
    if let Some(w) = app.win_mut() {
        w.open = [id].into();
    }
    app.edit = Some(Edit {
        kind: EditKind::Remark,
        label: label.to_owned(),
        text: String::new(),
    });
}

/// Keeps the cursor on the item it was on when new items came in above it: the row of that item
/// in the current list becomes the selected one.
pub fn follow(app: &mut App, win: &Win) -> usize {
    let seen = app.seen_notices.borrow().get(win.sel).cloned();
    let at = seen.and_then(|id| app.source.notices().iter().position(|n| n.id == id));
    let sel = at.unwrap_or(win.sel);
    if let Some(w) = app.win_mut() {
        w.sel = sel;
    }
    sel
}

/// The item the owner saw at the selected row: found by its id from the last draw; when it has
/// left the list the owner is told and nothing is answered.
fn picked(app: &mut App, win: &Win) -> Option<Notice> {
    let seen = app.seen_notices.borrow().get(win.sel).cloned();
    let live = app.source.notices();
    let Some(id) = seen else {
        return live.into_iter().nth(win.sel);
    };
    let found = live.into_iter().find(|n| n.id == id);
    if found.is_none() {
        // While the core is slow the list is the last one received, so nothing is known of the item.
        app.say(t(if app.source.waiting() {
            "notices.waiting"
        } else {
            "notices.gone"
        }));
    }
    found
}

/// The word of the kind column of an item.
fn kind_word(notice: &Notice) -> String {
    let seen_only = notice.options.len() == 1 && notice.options[0] == "Seen";
    t(match notice.kind {
        NoticeKind::Question if seen_only => "notices.kind_seen",
        NoticeKind::Question => "notices.kind_question",
        NoticeKind::Release => "notices.kind_release",
        NoticeKind::Security => "notices.kind_security",
        NoticeKind::Usage => "notices.kind_usage",
        NoticeKind::Other => "notices.kind_other",
    })
}

/// The option of a missing-tool item that switches the check off.
const SWITCH_OFF: &str = "Switch the check off";

/// The option of an item that needs the owner's reason: switching a tool check off, the no of a
/// template step, building without safety nets, the no of a release.
fn reason_option(notice: &Notice) -> Option<usize> {
    if notice.id.starts_with("inbox/tool/") {
        return notice.options.iter().position(|word| word == SWITCH_OFF);
    }
    if notice.id.starts_with("inbox/step/") {
        return notice.options.iter().position(|word| word == "No");
    }
    if notice.id.trim_start_matches("inbox/").starts_with("hot-spots-") {
        return notice
            .options
            .iter()
            .position(|word| word == "build without safety nets");
    }
    (notice.kind == NoticeKind::Release).then_some(1)
}

/// The toast of a refused answer: the reason the core gave, or a word for the other refusals.
pub(crate) fn refused_why(refusal: &Refusal, key: &str) -> String {
    let reason = match refusal {
        Refusal::Said(reason) => reason.clone(),
        Refusal::Unavailable => t("notices.why_unavailable"),
        Refusal::NotFound | Refusal::Finished => t("notices.why_gone"),
        Refusal::Already | Refusal::UsedBy(_) => t("notices.why_already"),
        Refusal::Invalid => t("notices.why_invalid"),
    };
    fill(key, &[("reason", &reason)])
}

/// Says how the answer went and keeps the selection on an item.
fn report(app: &mut App, notice: &Notice, word: &str, result: Result<(), Refusal>) {
    let done = match notice.kind {
        NoticeKind::Question | NoticeKind::Usage => "notices.done_question",
        NoticeKind::Release => "notices.done_release",
        NoticeKind::Security => "notices.done_security",
        NoticeKind::Other => "notices.done_other",
    };
    match result {
        Ok(()) => app.say(fill(done, &[("source", &notice.source), ("answer", word)])),
        Err(refusal) => app.say(refused_why(&refusal, "notices.refused_why")),
    }
    app.seen_notices.borrow_mut().clear();
    let left = app.source.notices().len();
    if let Some(w) = app.win_mut() {
        w.sel = w.sel.min(left.saturating_sub(1));
        w.line = 0;
    }
}

/// The answer rows of an item: one row when all fit together, else a row for every answer, its
/// word wrapped and the rest of it on text rows indented under the word.
pub(crate) fn answer_rows(answers: &[(String, String)]) -> Vec<Row> {
    let all: usize = answers.iter().map(|(k, w)| width_of(k) + width_of(w) + 5).sum();
    if all <= TEXT_W {
        return vec![keys(answers)];
    }
    let mut rows = Vec::new();
    for (key, word) in answers {
        let indent = width_of(key) + 1;
        // Keys rows and the rows under them start 2 columns in.
        let mut lines = folded(word, TEXT_W.saturating_sub(indent + 2)).into_iter();
        rows.push(keys(&[(key.clone(), lines.next().unwrap_or_default())]));
        rows.extend(lines.map(|line| text(format!("{}{line}", " ".repeat(indent + 2)))));
    }
    rows
}

fn width_of(s: &str) -> usize {
    usize::from(width(s))
}

/// The answer keys of an item with their words, in the order of the options.
fn answers(notice: &Notice) -> Vec<(String, String)> {
    if notice.kind.by_digit() {
        let numbered = notice.options.iter().enumerate();
        return numbered.map(|(k, word)| ((k + 1).to_string(), word.clone())).collect();
    }
    let pair = |key: &str, word: &str| (key.to_owned(), t(word));
    vec![pair("y", "notices.yes"), pair("n", "notices.no")]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::hit::Hit;
    use crate::sample::Sample;
    use crate::shot::{ctrl, press, render_text, sample_app, typed};
    use ratatui::crossterm::event::KeyCode;

    #[test]
    fn three_items_are_answered_in_the_window() {
        let mut app = sample_app();
        ctrl(&mut app, 'w');
        assert_eq!(app.source.notices().len(), 3);
        press(&mut app, &[KeyCode::Down]);
        typed(&mut app, "y");
        assert_eq!(app.win().map(|w| &w.page), Some(&Page::Notices));
        assert_eq!(app.source.notices().len(), 2);
        press(&mut app, &[KeyCode::Home]);
        typed(&mut app, "y9");
        assert_eq!(app.source.notices().len(), 2);
        typed(&mut app, "1n");
        assert!(app.source.notices().is_empty());
        let shown = render_text(&mut app, 160, 48);
        assert!(shown.contains(&t("notices.empty")));
        assert!(shown.contains(&format!("{}0", t("shell.notices"))));
    }

    #[test]
    fn a_refused_answer_says_why() {
        let mut app = sample_app();
        let notice = app.source.notices().remove(0);
        report(
            &mut app,
            &notice,
            "yes",
            Err(Refusal::Said("the session is busy".to_owned())),
        );
        assert_eq!(
            app.toast,
            Some(fill("notices.refused_why", &[("reason", "the session is busy")]))
        );
        report(&mut app, &notice, "yes", Err(Refusal::Unavailable));
        let why = t("notices.why_unavailable");
        assert_eq!(app.toast, Some(fill("notices.refused_why", &[("reason", &why)])));
    }

    #[test]
    fn an_answer_after_the_list_changed_reaches_the_item_the_owner_saw() {
        let mut app = sample_app();
        ctrl(&mut app, 'w');
        render_text(&mut app, 160, 48);
        press(&mut app, &[KeyCode::Down]);
        let ids: Vec<_> = app.source.notices().into_iter().map(|n| n.id).collect();
        // The first item leaves the list after the draw: the row under the cursor is now the third.
        assert_eq!(app.source.answer_notice(&ids[0], 0), Ok(()));
        typed(&mut app, "y");
        let left: Vec<_> = app.source.notices().into_iter().map(|n| n.id).collect();
        assert_eq!(left, [ids[2].clone()]);
    }

    fn long_options_item(options: Vec<String>) -> App {
        let mut sample = Sample::default();
        sample.notices.pending.insert(
            0,
            Notice {
                id: "inbox/owner-request/1/5".to_owned(),
                source: "shop-bot".to_owned(),
                text: "which?".to_owned(),
                kind: NoticeKind::Question,
                options,
                target: Target::Session("cart".to_owned()),
            },
        );
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        app
    }

    #[test]
    fn down_reaches_the_yes_no_keys_of_a_tall_item() {
        let questions: String = (1..=7)
            .map(|n| format!("{n}. question {n}\n{}", "detail\n".repeat(5)))
            .collect();
        let mut sample = Sample::default();
        sample.notices.pending.insert(
            0,
            Notice {
                id: "inbox/owner-request/1/6".to_owned(),
                source: "shop-bot".to_owned(),
                text: format!("plan\n{questions}confirm all?"),
                kind: NoticeKind::Other,
                options: Vec::new(),
                target: Target::Session("cart".to_owned()),
            },
        );
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        let item = app
            .source
            .notices()
            .iter()
            .position(|n| n.source == "shop-bot")
            .unwrap_or(0);
        if let Some(w) = app.win_mut() {
            w.sel = item;
        }
        let keys_in_view = |app: &App| {
            app.hits
                .iter()
                .any(|(_, h)| matches!(h, Hit::Answer(row, 'y') if *row == item))
        };
        let mut shown = render_text(&mut app, 160, 45);
        assert!(app.marks.over > 0 && !keys_in_view(&app), "{shown}");
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..app.marks.over {
            press(&mut app, &[KeyCode::Down]);
            shown = render_text(&mut app, 160, 45);
            seen.extend((1..=7).filter(|n| shown.contains(&format!("{n}. question {n}"))));
        }
        assert_eq!(seen.len(), 7);
        assert!(shown.contains("confirm all?") && keys_in_view(&app), "{shown}");
        assert_eq!(app.win().map(|w| w.sel), Some(item));
        let before = app.source.notices().len();
        typed(&mut app, "y");
        assert_eq!(app.source.notices().len(), before - 1);
    }

    #[test]
    fn long_options_wrap_and_are_shown_to_their_end() {
        let words = ["first", "second", "third"];
        let options = words.map(|w| format!("{} {w}end", "long words ".repeat(7))).to_vec();
        let mut app = long_options_item(options);
        let shown = render_text(&mut app, 80, 40);
        for w in words {
            assert!(shown.contains(&format!("{w}end")), "{shown}");
        }
    }

    #[test]
    fn a_line_that_fills_the_wrap_width_is_not_cut() {
        let option = format!("{}bbbbbb tail", "aaaaa ".repeat(8));
        let mut app = long_options_item(vec![option; 3]);
        let shown = render_text(&mut app, 80, 40);
        assert!(shown.contains("aaaaa bbbbbb"), "{shown}");
        assert!(shown.contains("tail"), "{shown}");
    }

    #[test]
    fn short_options_keep_one_row() {
        let rows = answer_rows(&answers(&Notice {
            id: "x".to_owned(),
            source: String::new(),
            text: String::new(),
            kind: NoticeKind::Question,
            options: vec!["a".to_owned(), "b".to_owned()],
            target: Target::Project(String::new()),
        }));
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn enter_on_a_release_opens_the_project_card() {
        let mut app = sample_app();
        ctrl(&mut app, 'w');
        press(&mut app, &[KeyCode::Down, KeyCode::Enter]);
        let card = Page::Project("shop-bot".to_owned());
        assert_eq!(app.win().map(|w| &w.page), Some(&card));
    }

    #[test]
    fn enter_on_a_question_of_a_session_opens_that_session() {
        let mut sample = Sample::default();
        sample.notices.pending.insert(
            0,
            Notice {
                id: "inbox/owner-request/1/4".to_owned(),
                source: "shop-bot".to_owned(),
                text: "which?".to_owned(),
                kind: NoticeKind::Question,
                options: vec!["a".to_owned()],
                target: Target::Session("cart".to_owned()),
            },
        );
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        let rows = app.source.notices();
        let row = rows.iter().position(|n| n.id == "inbox/owner-request/1/4");
        assert!(row.is_some_and(|row| row > 0));
        press(&mut app, &vec![KeyCode::Down; row.unwrap_or(0)]);
        press(&mut app, &[KeyCode::Enter]);
        assert_eq!(app.session, Some("cart".to_owned()));
    }

    #[test]
    fn the_end_of_a_long_title_is_on_a_small_screen() {
        let mut sample = Sample::default();
        let title = format!("{}the very end", "a long title ".repeat(12));
        sample.notices.pending.insert(
            0,
            Notice {
                id: "inbox/other/1".to_owned(),
                source: "shop-bot".to_owned(),
                text: title,
                kind: NoticeKind::Other,
                options: Vec::new(),
                target: Target::Project("shop-bot".to_owned()),
            },
        );
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        press(&mut app, &[KeyCode::Down]);
        let shown = render_text(&mut app, 80, 24);
        assert!(shown.contains("the very end"), "{shown}");
        assert!(!shown.contains('…'), "{shown}");
    }

    #[test]
    fn y_on_a_digit_item_says_its_own_text() {
        let mut sample = Sample::default();
        sample.notices.pending.push(Notice {
            id: "usage-1".to_owned(),
            source: "claude".to_owned(),
            text: "the limit is near".to_owned(),
            kind: NoticeKind::Usage,
            options: vec!["wait".to_owned(), "switch".to_owned()],
            target: Target::Session("shop-bot".to_owned()),
        });
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        typed(&mut app, "y");
        assert_eq!(app.toast, Some(t("notices.need_digit")));
        press(&mut app, &[KeyCode::Down, KeyCode::Down, KeyCode::Down]);
        typed(&mut app, "y");
        assert_eq!(app.toast, Some(t("notices.need_digit_usage")));
        assert_ne!(t("notices.need_digit_usage"), t("notices.need_digit"));
    }

    #[test]
    fn the_only_answer_of_a_check_with_nothing_to_analyse_asks_the_reason() {
        let mut sample = Sample::default();
        sample.notices.pending.insert(
            0,
            Notice {
                id: "inbox/tool/p/nothing-to-analyse-static".to_owned(),
                source: "shop-bot".to_owned(),
                text: "nothing to analyse".to_owned(),
                kind: NoticeKind::Question,
                options: vec![SWITCH_OFF.to_owned()],
                target: Target::Project("shop-bot".to_owned()),
            },
        );
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        let rows = app.source.notices();
        let row = rows.iter().position(|n| n.id.starts_with("inbox/tool/"));
        press(&mut app, &vec![KeyCode::Down; row.unwrap_or(0)]);
        typed(&mut app, "1");
        assert!(render_text(&mut app, 160, 48).contains(&t("notices.reason_entry")));
    }

    fn hot_spots_app() -> App {
        let mut sample = Sample::default();
        sample.notices.pending.insert(
            0,
            Notice {
                id: "inbox/hot-spots-p-1".to_owned(),
                source: "shop-bot".to_owned(),
                text: "the history cannot be read".to_owned(),
                kind: NoticeKind::Question,
                options: vec![
                    "read the history again".to_owned(),
                    "build without safety nets".to_owned(),
                ],
                target: Target::Project("shop-bot".to_owned()),
            },
        );
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        let rows = app.source.notices();
        let row = rows.iter().position(|n| n.id.contains("hot-spots-"));
        press(&mut app, &vec![KeyCode::Down; row.unwrap_or(0)]);
        app
    }

    #[test]
    fn building_without_safety_nets_opens_the_reason_entry() {
        let mut app = hot_spots_app();
        let before = app.source.notices().len();
        typed(&mut app, "2");
        assert!(render_text(&mut app, 160, 48).contains(&t("notices.reason_entry_no")));
        assert_eq!(app.source.notices().len(), before);
    }

    #[test]
    fn reading_the_history_again_answers_at_once() {
        let mut app = hot_spots_app();
        let before = app.source.notices().len();
        typed(&mut app, "1");
        assert!(app.edit.is_none());
        assert_eq!(app.source.notices().len(), before - 1);
    }

    #[test]
    fn the_footer_names_the_keys_of_the_selected_item() {
        let mut app = sample_app();
        ctrl(&mut app, 'w');
        let footer = |app: &App| {
            let view = app.win().map(|win| Notices.view(app, win));
            let hints = view.map(|v| v.hints).unwrap_or_default();
            hints.into_iter().map(|(key, _)| key).collect::<Vec<_>>()
        };
        for row in 0..app.source.notices().len() {
            let notice = app.source.notices().into_iter().nth(row);
            let keys: &[&str] = match notice.map(|n| n.kind.by_digit()) {
                Some(true) => &["↑↓", "1–9", "Enter", "Esc"],
                _ => &["↑↓", "y", "n", "Enter", "Esc"],
            };
            assert_eq!(footer(&app), keys, "row {row}");
            press(&mut app, &[KeyCode::Down]);
        }
    }

    #[test]
    fn a_key_goes_to_the_item_seen_not_to_the_row() {
        let mut app = sample_app();
        ctrl(&mut app, 'w');
        press(&mut app, &[KeyCode::Down]);
        render_text(&mut app, 160, 48);
        let first = app.source.notices()[0].id.clone();
        assert!(app.source.answer_notice(&first, 0).is_ok());
        typed(&mut app, "y");
        let left: Vec<_> = app.source.notices().into_iter().map(|n| n.id).collect();
        assert_eq!(left, ["security-standard-build"]);
    }

    #[test]
    fn an_item_that_left_gives_the_toast_and_no_answer() {
        let mut app = sample_app();
        ctrl(&mut app, 'w');
        press(&mut app, &[KeyCode::Down]);
        render_text(&mut app, 160, 48);
        assert!(app.source.answer_notice("release-shop-bot", 0).is_ok());
        typed(&mut app, "y");
        assert_eq!(app.toast, Some(t("notices.gone")));
        assert_eq!(app.source.notices().len(), 2);
    }

    #[test]
    fn the_window_says_it_waits_for_the_core_and_keeps_the_list() {
        let mut app = sample_app();
        ctrl(&mut app, 'w');
        let line = t("notices.waiting");
        assert!(!render_text(&mut app, 160, 48).contains(&line));
        let mut sample = Sample::default();
        sample.notices.waiting = true;
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        let shown = render_text(&mut app, 160, 48);
        assert!(shown.contains(&line), "{shown}");
        assert!(
            shown.contains("release-shop-bot") || shown.contains("shop-bot"),
            "{shown}"
        );
    }

    #[test]
    fn a_missing_item_while_waiting_is_not_called_gone() {
        let mut sample = Sample::default();
        sample.notices.waiting = true;
        let mut app = App::new(Box::new(sample));
        ctrl(&mut app, 'w');
        press(&mut app, &[KeyCode::Down]);
        render_text(&mut app, 160, 48);
        assert!(app.source.answer_notice("release-shop-bot", 0).is_ok());
        typed(&mut app, "y");
        assert_eq!(app.toast, Some(t("notices.waiting")));
    }
}
