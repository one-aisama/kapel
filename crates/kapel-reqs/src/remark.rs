//! The plan item of the owner's remark, placed by the center under the remark or a version (R-033, R-031).

use kapel_merge::version::{Channels, Version};
use kapel_model::{ItemStatus, Role};
use kapel_plan::Item;
use kapel_word::{OwnerWord, PlanChange, Verdict, WordKind};

const REMARK: &str = "remark:";
const VERSION: &str = "version:";

/// A recorded remark of the owner about the product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remark {
    pub id: String,
    pub text: String,
}

/// The parent named for the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parent<'a> {
    Remark(&'a str),
    Version(Version),
}

/// What the center gives to place the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placing<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub wave: u32,
    pub view: bool,
    pub parent: Parent<'a>,
}

/// Why the parent was not written, the item was not placed or not discarded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    UnknownRemark,
    UnknownVersion,
    NotCenter,
    EmptyId,
    EmptyTitle,
    RemarkItem,
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// Whether the value has leading or trailing whitespace.
fn spaced(value: &str) -> bool {
    value.trim() != value
}

/// The parent as written in `Item::parent`, for a remark or a version that exists.
pub fn written_parent(parent: Parent<'_>, remarks: &[Remark], channels: &Channels) -> Result<String, Refusal> {
    match parent {
        Parent::Remark(id) => {
            let recorded = |r: &Remark| r.id == id && !spaced(id) && !blank(&r.id) && !blank(&r.text);
            if !remarks.iter().any(recorded) {
                return Err(Refusal::UnknownRemark);
            }
            Ok(format!("{REMARK}{id}"))
        }
        Parent::Version(version) => {
            if !channels.versions.iter().any(|r| r.version == version) {
                return Err(Refusal::UnknownVersion);
            }
            Ok(format!("{VERSION}{version}"))
        }
    }
}

/// The plan item of a remark, placed by the center only (R-031).
pub fn place_item(role: Role, placing: Placing<'_>, remarks: &[Remark], channels: &Channels) -> Result<Item, Refusal> {
    if role != Role::Center {
        return Err(Refusal::NotCenter);
    }
    if blank(placing.id) || spaced(placing.id) {
        return Err(Refusal::EmptyId);
    }
    if blank(placing.title) {
        return Err(Refusal::EmptyTitle);
    }
    let parent = written_parent(placing.parent, remarks, channels)?;
    Ok(Item {
        id: placing.id.to_string(),
        title: placing.title.trim().to_string(),
        parent: vec![parent],
        wave: placing.wave,
        unclear: false,
        view: placing.view,
    })
}

/// Whether a parent of the item is written as a remark of the owner or a version.
pub fn is_remark_item(item: &Item) -> bool {
    item.parent.iter().any(|parent| {
        let remark = parent.strip_prefix(REMARK).is_some_and(|id| !blank(id));
        let version = parent.strip_prefix(VERSION);
        remark || version.is_some_and(|number| number.parse::<Version>().is_ok())
    })
}

/// A plan item word with this change on this item of this project, and not a no.
fn allows(word: &OwnerWord, change: PlanChange, project: &str, target: &str) -> bool {
    word.kind == WordKind::PlanItem
        && word.plan_change == Some(change)
        && word.subject.project == project
        && word.subject.target == target
        && word.verdict != Some(Verdict::No)
}

/// Check of a requested status: only the owner's word withdraws or defers a remark item (R-033, R-045).
pub fn check_status(
    item: &Item,
    status: ItemStatus,
    project: &str,
    kapel_word: Option<&OwnerWord>,
) -> Result<(), Refusal> {
    let change = match status {
        ItemStatus::Dropped => PlanChange::Withdraw,
        ItemStatus::Postponed => PlanChange::Defer,
        _ => return Ok(()),
    };
    if is_remark_item(item) && !kapel_word.is_some_and(|word| allows(word, change, project, &item.id)) {
        return Err(Refusal::RemarkItem);
    }
    Ok(())
}

/// Check of a rejection 'without a parent': a remark item is not rejected (R-033).
pub fn check_reject_without_parent(item: &Item) -> Result<(), Refusal> {
    if is_remark_item(item) {
        return Err(Refusal::RemarkItem);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use kapel_merge::version::VersionError;
    use kapel_word::Subject;

    use super::*;

    fn records() -> ([Remark; 4], Channels) {
        let remark = |id: &str, text: &str| Remark {
            id: id.into(),
            text: text.into(),
        };
        let remarks = [
            remark("7", "broke"),
            remark("8", " "),
            remark(" ", "not like that"),
            remark(" 7", "broke"),
        ];
        let mut channels = Channels::default();
        let published: Result<Version, VersionError> = channels.publish_green(1);
        assert!(published.is_ok());
        (remarks, channels)
    }

    fn written(parent: Parent<'_>) -> Result<String, Refusal> {
        let (remarks, channels) = records();
        written_parent(parent, &remarks, &channels)
    }

    fn placed(role: Role, id: &str, title: &str, parent: Parent<'_>) -> Result<Item, Refusal> {
        let (remarks, channels) = records();
        let placing = Placing {
            id,
            title,
            wave: 3,
            view: true,
            parent,
        };
        place_item(role, placing, &remarks, &channels)
    }

    fn version(patch: u32) -> Parent<'static> {
        Parent::Version(Version {
            major: 0,
            minor: 1,
            patch,
        })
    }

    fn item(parent: &[&str]) -> Item {
        Item {
            id: "P-1".into(),
            title: "t".into(),
            parent: parent.iter().map(|p| p.to_string()).collect(),
            wave: 1,
            unclear: false,
            view: false,
        }
    }

    #[test]
    fn an_existing_remark_or_version_is_written() {
        assert_eq!(written(Parent::Remark("7")), Ok("remark:7".into()));
        assert_eq!(written(version(0)), Ok("version:0.1.0".into()));
    }

    #[test]
    fn a_missing_remark_is_refused() {
        for id in ["9", "8", " ", ""] {
            assert_eq!(written(Parent::Remark(id)), Err(Refusal::UnknownRemark), "{id:?}");
        }
    }

    #[test]
    fn a_missing_version_is_refused() {
        assert_eq!(written(version(1)), Err(Refusal::UnknownVersion));
    }

    #[test]
    fn the_center_places_an_item_with_each_kind_of_parent() {
        for (parent, text) in [(Parent::Remark("7"), "remark:7"), (version(0), "version:0.1.0")] {
            let want = Item {
                id: "P-2".into(),
                title: "fix".into(),
                parent: vec![text.into()],
                wave: 3,
                unclear: false,
                view: true,
            };
            assert_eq!(placed(Role::Center, "P-2", "fix", parent), Ok(want));
        }
    }

    #[test]
    fn every_other_role_is_refused() {
        for role in [Role::Executor, Role::Reviewer, Role::Program, Role::Owner] {
            let refused = placed(role, "P-2", "fix", Parent::Remark("7"));
            assert_eq!(refused, Err(Refusal::NotCenter), "{role:?}");
        }
    }

    #[test]
    fn an_empty_id_or_title_is_refused() {
        for empty in ["", " "] {
            let no_id = placed(Role::Center, empty, "fix", Parent::Remark("7"));
            assert_eq!(no_id, Err(Refusal::EmptyId), "{empty:?}");
            let no_title = placed(Role::Center, "P-2", empty, Parent::Remark("7"));
            assert_eq!(no_title, Err(Refusal::EmptyTitle), "{empty:?}");
        }
    }

    #[test]
    fn a_spaced_item_id_is_refused() {
        for id in [" P-2", "P-2 ", "\tP-2\n"] {
            let refused = placed(Role::Center, id, "fix", Parent::Remark("7"));
            assert_eq!(refused, Err(Refusal::EmptyId), "{id:?}");
        }
    }

    #[test]
    fn a_spaced_remark_id_is_refused_even_when_recorded() {
        for id in [" 7", "7 "] {
            assert_eq!(written(Parent::Remark(id)), Err(Refusal::UnknownRemark), "{id:?}");
            let refused = placed(Role::Center, "P-2", "fix", Parent::Remark(id));
            assert_eq!(refused, Err(Refusal::UnknownRemark), "{id:?}");
        }
    }

    #[test]
    fn the_title_is_stored_trimmed() {
        let stored = placed(Role::Center, "P-2", " fix it\n", Parent::Remark("7"));
        assert_eq!(stored.map(|item| item.title), Ok("fix it".into()));
    }

    #[test]
    fn an_item_with_a_missing_parent_is_not_placed() {
        let missing = [
            (Parent::Remark("9"), Refusal::UnknownRemark),
            (version(1), Refusal::UnknownVersion),
        ];
        for (parent, refusal) in missing {
            assert_eq!(placed(Role::Center, "P-2", "fix", parent), Err(refusal));
        }
    }

    #[test]
    fn only_a_remark_or_version_parent_makes_a_remark_item() {
        assert!(is_remark_item(&item(&["R-033", "remark:7"])));
        assert!(is_remark_item(&item(&["version:0.1.0"])));
        for other in ["R-033", "P-2", "remark:", "remark: ", "version:", "version:next"] {
            assert!(!is_remark_item(&item(&[other])), "{other}");
        }
        assert!(!is_remark_item(&item(&[])));
    }

    const GUARDED: [(ItemStatus, PlanChange); 2] = [
        (ItemStatus::Dropped, PlanChange::Withdraw),
        (ItemStatus::Postponed, PlanChange::Defer),
    ];

    fn owner_word(change: PlanChange) -> OwnerWord {
        OwnerWord {
            kind: WordKind::PlanItem,
            text: "yes".into(),
            subject: Subject {
                project: "kapel".into(),
                target: "P-1".into(),
            },
            at_ms: 1,
            verdict: Some(Verdict::Yes),
            reason: None,
            plan_change: Some(change),
        }
    }

    #[test]
    fn the_owners_word_withdraws_or_defers_a_remark_item() {
        for (status, change) in GUARDED {
            for verdict in [Some(Verdict::Yes), None] {
                let mut word = owner_word(change);
                word.verdict = verdict;
                let passed = check_status(&item(&["remark:7"]), status, "kapel", Some(&word));
                assert_eq!(passed, Ok(()), "{status:?} {verdict:?}");
            }
        }
    }

    #[test]
    fn without_the_owners_word_a_remark_item_is_not_withdrawn_or_deferred() {
        for ((status, _), parent) in GUARDED.into_iter().zip(["remark:7", "version:0.1.0"]) {
            for view in [false, true] {
                let mut asked = item(&[parent]);
                asked.view = view;
                let refused = check_status(&asked, status, "kapel", None);
                assert_eq!(refused, Err(Refusal::RemarkItem), "{status:?} {view}");
            }
        }
    }

    #[test]
    fn a_word_that_does_not_fit_is_refused() {
        let spoiled: [fn(&mut OwnerWord); 6] = [
            |w| w.kind = WordKind::View,
            |w| w.plan_change = Some(PlanChange::Override),
            |w| w.plan_change = None,
            |w| w.subject.project = "other".into(),
            |w| w.subject.target = "P-2".into(),
            |w| w.verdict = Some(Verdict::No),
        ];
        for (status, change) in GUARDED {
            for (case, spoil) in spoiled.iter().enumerate() {
                let mut word = owner_word(change);
                spoil(&mut word);
                let refused = check_status(&item(&["remark:7"]), status, "kapel", Some(&word));
                assert_eq!(refused, Err(Refusal::RemarkItem), "{status:?} {case}");
            }
        }
    }

    #[test]
    fn the_word_for_the_other_change_is_refused() {
        for ((status, _), (_, wrong)) in GUARDED.into_iter().zip(GUARDED.into_iter().rev()) {
            let word = owner_word(wrong);
            let refused = check_status(&item(&["remark:7"]), status, "kapel", Some(&word));
            assert_eq!(refused, Err(Refusal::RemarkItem), "{status:?}");
        }
    }

    #[test]
    fn other_statuses_and_other_items_pass_the_status_check() {
        use ItemStatus::{Coarse, Detailed, Done, InProgress};
        for status in [Coarse, Detailed, InProgress, Done] {
            let passed = check_status(&item(&["remark:7"]), status, "kapel", None);
            assert_eq!(passed, Ok(()), "{status:?}");
        }
        for (status, _) in GUARDED {
            assert_eq!(check_status(&item(&["R-033"]), status, "kapel", None), Ok(()));
        }
    }

    #[test]
    fn a_remark_item_is_not_rejected_as_without_a_parent() {
        for parent in ["remark:7", "version:0.1.0"] {
            let refused = check_reject_without_parent(&item(&[parent]));
            assert_eq!(refused, Err(Refusal::RemarkItem), "{parent}");
        }
    }

    #[test]
    fn another_item_may_be_rejected_as_without_a_parent() {
        for other in [item(&["R-033"]), item(&[])] {
            assert_eq!(check_reject_without_parent(&other), Ok(()));
        }
    }
}
