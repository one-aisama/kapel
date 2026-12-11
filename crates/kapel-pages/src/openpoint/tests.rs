//! Tests of the replies to a retelling item with an open point.

use super::*;

fn options() -> Vec<String> {
    ["Left", "Right", "No"].map(String::from).to_vec()
}

fn choice(index: u32) -> Reply {
    Reply::Choice {
        index,
        text: "No".into(),
    }
}

#[test]
fn the_three_choices_answer_as_stated() {
    let no = |reason: &str| Ok(Reply::No { reason: reason.into() });
    assert_eq!(verdict(&options(), choice(0)), no("Still to settle, answered: Left"));
    assert_eq!(verdict(&options(), choice(1)), no("Still to settle, answered: Right"));
    assert_eq!(verdict(&options(), choice(2)), no("No"));
    assert!(verdict(&options(), choice(3)).is_err());
}

#[test]
fn a_bare_yes_is_refused_and_only_open_retellings_count() {
    let yes = Reply::Yes { text: "yes".into() };
    assert!(verdict(&options(), yes).is_err());
    assert!(is_open_point("step/p/1", "retelling-1@x", &options()));
    assert!(!is_open_point(
        "step/p/1",
        "retelling-1@x",
        &["Yes".into(), "No".into()]
    ));
    assert!(!is_open_point("step/p/1", "R-001@x", &options()));
}
