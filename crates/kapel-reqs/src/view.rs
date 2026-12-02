//! The owner confirms only the records of their view of the product (R-026).

use std::fmt;

use kapel_word::{OwnerWord, Verdict, WordKind};
use sha2::{Digest, Sha256};

use crate::doc::{self, Block, Heading};

/// Whose record a requirement is, as its `Origin` field says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// `owner's view`: the only kind the owner is asked to confirm.
    View,
    /// `owner's decision`.
    Decision,
    Derived,
}

impl Origin {
    /// The mark of an `Origin` value, by its beginning; `None` for an unknown one.
    pub fn of(field: &str) -> Option<Origin> {
        [
            ("owner's view", Self::View),
            ("owner's decision", Self::Decision),
            ("derived", Self::Derived),
        ]
        .into_iter()
        .find_map(|(start, origin)| field.starts_with(start).then_some(origin))
    }
}

/// The target of the View word on a requirement: `R-NNN@<fingerprint>`, the SHA-256
/// of its title, What and Check; `None` for a malformed heading.
pub fn target(block: &Block) -> Option<String> {
    let Heading::Requirement { number, name } = &block.heading else {
        return None;
    };
    let what = block.what.as_deref().unwrap_or_default();
    let check = block.check.as_deref().unwrap_or_default();
    // Parsed fields hold no line feed, so it separates them unambiguously.
    let fingerprint = Sha256::digest(format!("{name}\n{what}\n{check}"));
    Some(format!("R-{number:03}@{fingerprint:x}"))
}

/// The numbers and word targets of the View records, in document order.
fn view_records(document: &str) -> impl Iterator<Item = (u16, String)> {
    doc::parse(document).into_iter().filter_map(|block| {
        let Heading::Requirement { number, .. } = block.heading else {
            return None;
        };
        if Origin::of(block.origin.as_deref()?)? != Origin::View {
            return None;
        }
        Some((number, target(&block)?))
    })
}

/// Whether the latest View word of this project on this target says yes; `words` are
/// in journal order. Words of another kind, project or target are skipped.
fn confirmed(words: &[OwnerWord], project: &str, target: &str) -> bool {
    words
        .iter()
        .rev()
        .find(|word| word.kind == WordKind::View && word.subject.project == project && word.subject.target == target)
        .is_some_and(|word| word.verdict == Some(Verdict::Yes))
}

/// The View records that wait for the owner's confirmation, in document order;
/// `words` are in journal order, and the latest View word on a record decides.
pub fn waiting(document: &str, project: &str, words: &[OwnerWord]) -> Vec<u16> {
    view_records(document)
        .filter(|(_, target)| !confirmed(words, project, target))
        .map(|(number, _)| number)
        .collect()
}

/// Requested confirmations of numbers that are not View records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotView(pub Vec<u16>);

impl fmt::Display for NotView {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<String> = self.0.iter().map(|number| format!("R-{number:03}")).collect();
        write!(
            out,
            "not records of the owner's view, no confirmation is asked: {}",
            names.join(", ")
        )
    }
}

impl std::error::Error for NotView {}

/// Refuses the requested confirmations unless every number is a View record;
/// the error names the others in the order they were requested.
pub fn check_requested(document: &str, requested: &[u16]) -> Result<(), NotView> {
    let views: Vec<u16> = view_records(document).map(|(number, _)| number).collect();
    let refused: Vec<u16> = requested
        .iter()
        .copied()
        .filter(|number| !views.contains(number))
        .collect();
    if refused.is_empty() {
        Ok(())
    } else {
        Err(NotView(refused))
    }
}

#[cfg(test)]
mod tests {
    use kapel_word::Subject;

    use super::*;

    const DOCUMENT: &str = "\
### R-003 Seen
- What: a page
- Check: open it
- Origin: owner's view (frame 1)
### R-004 Decided
- Origin: owner's decision
### R-005 Made
- Origin: derived
### R-001 Also seen
- Origin: owner's view
";

    fn word(kind: WordKind, verdict: Option<Verdict>, project: &str, target: &str) -> OwnerWord {
        OwnerWord {
            kind,
            text: "ok".into(),
            subject: Subject {
                project: project.into(),
                target: target.into(),
            },
            at_ms: 1,
            verdict,
            reason: None,
            plan_change: None,
        }
    }

    /// The current target of the record of `DOCUMENT` with this number.
    fn current(number: u16) -> String {
        let prefix = format!("R-{number:03}@");
        let blocks = doc::parse(DOCUMENT);
        let mut targets = blocks.iter().filter_map(target);
        targets.find(|t| t.starts_with(&prefix)).unwrap_or_default()
    }

    /// A yes of kind View on project `p`, given for the current text of the record.
    fn yes_for(number: u16) -> OwnerWord {
        word(WordKind::View, Some(Verdict::Yes), "p", &current(number))
    }

    /// `sha256sum` of `Seen`, `a page` and `open it` joined by line feeds, no final one.
    const PINNED: &str = "R-003@213ce8fbb79c93cdacc24b8fc29e4f9e3537f0bb58d4c599386ca712356d4251";

    #[test]
    fn the_fingerprint_of_a_fixed_record_is_pinned() {
        let record = "### R-003 Seen\n- What: a page\n- Check: open it\n";
        let targets: Vec<_> = doc::parse(record).iter().map(target).collect();
        assert_eq!(targets, [Some(PINNED.to_owned())]);
    }

    #[test]
    fn origin_source_and_position_do_not_change_the_target() {
        let moved = "\
## Another section
### R-001 Before it
- What: another
### R-003 Seen
- Origin: derived
- Source: other notes
- What: a page
- Check: open it
";
        for document in [DOCUMENT, moved] {
            let blocks = doc::parse(document);
            let mut targets = blocks.iter().filter_map(target);
            assert!(targets.any(|t| t == PINNED), "{document}");
        }
    }

    #[test]
    fn the_three_origins_stay_distinct() {
        assert_eq!(Origin::of("owner's view (frame 1)"), Some(Origin::View));
        assert_eq!(Origin::of("owner's decision"), Some(Origin::Decision));
        assert_eq!(Origin::of("derived"), Some(Origin::Derived));
        assert_eq!(Origin::of("the owner's view"), None);
    }

    #[test]
    fn only_view_records_wait_in_document_order() {
        assert_eq!(waiting(DOCUMENT, "p", &[]), [3, 1]);
    }

    #[test]
    fn a_yes_of_kind_view_confirms_its_record() {
        assert_eq!(waiting(DOCUMENT, "p", &[yes_for(3)]), [1]);
    }

    #[test]
    fn a_changed_what_check_or_title_waits_again() {
        let words = [yes_for(3), yes_for(1)];
        for (old, new) in [("a page", "two pages"), ("open it", "close it"), ("Seen", "Shown")] {
            let changed = DOCUMENT.replace(old, new);
            assert_eq!(waiting(&changed, "p", &words), [3], "{new}");
        }
    }

    #[test]
    fn an_unchanged_record_stays_confirmed_when_another_changes() {
        let changed = DOCUMENT.replace("### R-004 Decided", "### R-004 Redone");
        let changed = changed.replace("a page", "two pages");
        assert_eq!(waiting(&changed, "p", &[yes_for(1)]), [3]);
    }

    #[test]
    fn a_bare_number_target_does_not_confirm() {
        let bare = word(WordKind::View, Some(Verdict::Yes), "p", "R-003");
        assert_eq!(waiting(DOCUMENT, "p", &[bare]), [3, 1]);
    }

    #[test]
    fn any_other_word_does_not_confirm() {
        let yes = Some(Verdict::Yes);
        let seen = current(3);
        let words = [
            word(WordKind::View, Some(Verdict::No), "p", &seen),
            word(WordKind::View, None, "p", &seen),
            word(WordKind::Version, yes, "p", &seen),
            word(WordKind::View, yes, "other", &seen),
            yes_for(4),
        ];
        assert_eq!(waiting(DOCUMENT, "p", &words), [3, 1]);
    }

    #[test]
    fn the_latest_view_word_on_a_record_decides() {
        let seen = current(3);
        let no = || word(WordKind::View, Some(Verdict::No), "p", &seen);
        let unsaid = word(WordKind::View, None, "p", &seen);
        assert_eq!(waiting(DOCUMENT, "p", &[yes_for(3), no()]), [3, 1]);
        assert_eq!(waiting(DOCUMENT, "p", &[no(), yes_for(3)]), [1]);
        assert_eq!(waiting(DOCUMENT, "p", &[yes_for(3), unsaid]), [3, 1]);
    }

    #[test]
    fn a_later_unrelated_no_changes_nothing() {
        let no = Some(Verdict::No);
        let seen = current(3);
        let unrelated = [
            word(WordKind::Version, no, "p", &seen),
            word(WordKind::View, no, "other", &seen),
            word(WordKind::View, no, "p", &current(4)),
        ];
        for later in unrelated {
            assert_eq!(waiting(DOCUMENT, "p", &[yes_for(3), later]), [1]);
        }
    }

    #[test]
    fn requests_for_view_records_pass() {
        assert_eq!(check_requested(DOCUMENT, &[1, 3]), Ok(()));
    }

    #[test]
    fn every_other_requested_number_is_refused_and_named() {
        let refused = check_requested(DOCUMENT, &[3, 4, 5, 99]);
        assert_eq!(refused, Err(NotView(vec![4, 5, 99])));
        let text = NotView(vec![4, 5]).to_string();
        assert!(text.ends_with(": R-004, R-005"), "{text}");
    }
}
