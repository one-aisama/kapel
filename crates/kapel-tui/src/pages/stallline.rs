//! The line that tells why nothing moves, for the home screen and the Notifications page (R-124).

use crate::text::{fill, t};
use kapel_link::Stall;

/// The plain words of a wait reason; a reason of no known kind is shown as it is.
pub fn slot_reason(reason: &str) -> String {
    match reason {
        "busy" => t("common.slot_busy"),
        "no device" => t("common.slot_no_device"),
        "limiter busy" => t("common.slot_limiter"),
        other => other.to_owned(),
    }
}

/// One text from the parts of the fact that are not zero.
pub fn stall_line(stall: &Stall) -> String {
    let mut files: Vec<&str> = stall.held.iter().flat_map(|h| &h.files).map(String::as_str).collect();
    files.dedup();
    let held = fill(
        "common.stall_held",
        &[("files", &files.join(", ")), ("n", &stall.held.len().to_string())],
    );
    let reasons: Vec<String> = stall
        .slot_reasons
        .iter()
        .map(|(r, n)| format!("{} x{n}", slot_reason(r)))
        .collect();
    let slot = fill(
        "common.stall_slot",
        &[("n", &stall.waits_slot.to_string()), ("reasons", &reasons.join(", "))],
    );
    let parts = [
        (!stall.held.is_empty()).then_some(held),
        (stall.waits_owner > 0).then(|| fill("common.stall_owner", &[("n", &stall.waits_owner.to_string())])),
        (stall.stuck > 0).then(|| fill("common.stall_stuck", &[("n", &stall.stuck.to_string())])),
        (stall.waits_slot > 0).then_some(slot),
    ];
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    fill("common.stall_line", &[("parts", &parts.join(", "))])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::pages::Page;
    use crate::sample::Sample;
    use crate::shot::render_text;
    use crate::text::{Lang, set_lang, t};
    use kapel_link::HeldMerges;

    fn app(stall: Option<Stall>) -> App {
        let mut sample = Sample::default();
        sample.notices.stall = stall;
        App::new(Box::new(sample))
    }

    fn fact() -> Stall {
        let held = HeldMerges {
            project: "shop-bot".to_owned(),
            files: vec!["a.rs".to_owned(), "b.rs".to_owned()],
        };
        Stall {
            held: vec![held],
            waits_owner: 3,
            stuck: 0,
            waits_slot: 0,
            slot_reasons: Vec::new(),
        }
    }

    #[test]
    fn both_pages_show_the_line_in_both_languages() {
        let mut lines = Vec::new();
        for lang in [Lang::En, Lang::Ru] {
            set_lang(lang);
            let want = stall_line(&fact());
            lines.push(want.clone());
            let mut home = app(Some(fact()));
            assert!(render_text(&mut home, 160, 48).contains(&want), "home {lang:?}");
            let mut notices = app(Some(fact()));
            notices.go(Page::Notices);
            assert!(render_text(&mut notices, 160, 48).contains(&want), "notices {lang:?}");
        }
        assert_eq!(
            lines[0],
            "Nothing moves: merges held by a.rs, b.rs (projects: 1), waiting for an answer: 3"
        );
        assert_ne!(lines[0], lines[1]);
    }

    #[test]
    fn waiting_for_a_slot_is_told_with_its_reasons() {
        set_lang(Lang::En);
        let stall = Stall {
            held: Vec::new(),
            waits_slot: 3,
            slot_reasons: vec![("busy".to_owned(), 2), ("no device".to_owned(), 1)],
            ..fact()
        };
        assert_eq!(
            stall_line(&stall),
            "Nothing moves: waiting for an answer: 3, 3 units wait for a slot: all devices busy x2, no device fits x1"
        );
    }

    #[test]
    fn a_stall_without_waits_slot_is_told_as_before() {
        set_lang(Lang::En);
        assert!(!stall_line(&fact()).contains("slot"));
    }

    #[test]
    fn without_a_stall_no_page_shows_the_line() {
        for lang in [Lang::En, Lang::Ru] {
            set_lang(lang);
            let head = t("common.stall_line").replace("{parts}", "");
            let mut home = app(None);
            assert!(!render_text(&mut home, 160, 48).contains(&head));
            let mut notices = app(None);
            notices.go(Page::Notices);
            assert!(!render_text(&mut notices, 160, 48).contains(&head));
        }
    }
}
