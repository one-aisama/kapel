//! The line that tells why nothing moves, for the home screen and the Notifications page (R-124).

use crate::text::fill;
use kapel_link::Stall;

/// One text from the parts of the fact that are not zero.
pub fn stall_line(stall: &Stall) -> String {
    let mut files: Vec<&str> = stall.held.iter().flat_map(|h| &h.files).map(String::as_str).collect();
    files.dedup();
    let held = fill(
        "common.stall_held",
        &[("files", &files.join(", ")), ("n", &stall.held.len().to_string())],
    );
    let parts = [
        (!stall.held.is_empty()).then_some(held),
        (stall.waits_owner > 0).then(|| fill("common.stall_owner", &[("n", &stall.waits_owner.to_string())])),
        (stall.stuck > 0).then(|| fill("common.stall_stuck", &[("n", &stall.stuck.to_string())])),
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
        }
    }

    #[test]
    fn both_pages_show_the_line_in_both_languages() {
        for (lang, want) in [
            (
                Lang::En,
                "Nothing moves: merges held by a.rs, b.rs (projects: 1), waiting for an answer: 3",
            ),
            (
                Lang::Ru,
                "Ничего не движется: слияния держат a.rs, b.rs (проектов: 1), ждут ответа: 3",
            ),
        ] {
            set_lang(lang);
            assert_eq!(stall_line(&fact()), want);
            let mut home = app(Some(fact()));
            assert!(render_text(&mut home, 160, 48).contains(want), "home {lang:?}");
            let mut notices = app(Some(fact()));
            notices.go(Page::Notices);
            assert!(render_text(&mut notices, 160, 48).contains(want), "notices {lang:?}");
        }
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
