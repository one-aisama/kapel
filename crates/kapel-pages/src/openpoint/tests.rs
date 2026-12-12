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

const TITLE: &str = "a list\nStill to settle: which?";

#[test]
fn a_choice_stays_a_choice_and_the_last_option_is_a_no() {
    let chosen = |index, text: &str| {
        Ok(Reply::Choice {
            index,
            text: text.into(),
        })
    };
    let said = |index| reply(TITLE, &options(), choice(index));
    assert_eq!(said(0), chosen(0, "Chose \"Left\" for the open point: which?"));
    assert_eq!(said(1), chosen(1, "Chose \"Right\" for the open point: which?"));
    assert_eq!(said(2), Ok(Reply::No { reason: "No".into() }));
    assert!(said(3).is_err());
}

#[test]
fn a_bare_yes_is_refused_and_only_open_retellings_count() {
    let yes = Reply::Yes { text: "yes".into() };
    assert!(reply(TITLE, &options(), yes).is_err());
    assert!(is_open_point("step/p/1", "retelling-1@x", &options()));
    assert!(!is_open_point(
        "step/p/1",
        "retelling-1@x",
        &["Yes".into(), "No".into()]
    ));
    assert!(!is_open_point("step/p/1", "R-001@x", &options()));
}
