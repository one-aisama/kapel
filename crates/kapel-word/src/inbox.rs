//! The inbox list: items waiting for the owner across projects and option questions (R-017, R-019).

use crate::inbox_kind::InboxKind;
use crate::word::{PlanChange, WordKind};

/// Whether an item still waits for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemState {
    Open,
    Answered { word_target: String },
}

/// One thing waiting for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxItem {
    pub id: String,
    pub project: String,
    pub kind: InboxKind,
    pub title: String,
    pub options: Vec<String>,
    pub recommended: Option<usize>,
    /// Unit that waits for the answer.
    pub waits_unit: Option<String>,
    /// For a `PlanItemChange` item: the proposed change, so the answer can record a plan item word.
    pub plan_change: Option<PlanChange>,
    pub state: ItemState,
}

/// Why an item could not be made or added.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxError {
    OptionCount,
    RecommendationOutside,
    DuplicateId,
    /// The kind needs data that only its own constructor sets.
    KindNeedsData,
}

impl InboxItem {
    /// An item without options; a kind that needs data has its own constructor and is refused here.
    pub fn new(id: &str, project: &str, kind: InboxKind, title: &str) -> Result<Self, InboxError> {
        match kind {
            InboxKind::ViewQuestion | InboxKind::PlanItemChange => Err(InboxError::KindNeedsData),
            _ => Ok(Self::base(id, project, kind, title)),
        }
    }

    fn base(id: &str, project: &str, kind: InboxKind, title: &str) -> Self {
        Self {
            id: id.into(),
            project: project.into(),
            kind,
            title: title.into(),
            options: Vec::new(),
            recommended: None,
            waits_unit: None,
            plan_change: None,
            state: ItemState::Open,
        }
    }

    /// A question on a view: 2 or 3 options and a recommendation inside them (R-019).
    pub fn question(
        id: &str,
        project: &str,
        title: &str,
        options: Vec<String>,
        recommended: usize,
        waits_unit: Option<String>,
    ) -> Result<Self, InboxError> {
        if !(2..=3).contains(&options.len()) {
            return Err(InboxError::OptionCount);
        }
        if recommended >= options.len() {
            return Err(InboxError::RecommendationOutside);
        }
        Ok(Self {
            options,
            recommended: Some(recommended),
            waits_unit,
            ..Self::base(id, project, InboxKind::ViewQuestion, title)
        })
    }

    /// A plan item change carrying the proposed change, so the answer can record a plan item word.
    pub fn plan_item(id: &str, project: &str, title: &str, change: PlanChange) -> Self {
        Self {
            plan_change: Some(change),
            ..Self::base(id, project, InboxKind::PlanItemChange, title)
        }
    }
}

/// The kind of word that answers an item of this kind.
///
/// Assumption of the planner: the owner's acknowledgement of a rollback message is recorded
/// as a version word.
pub fn word_kind_for(kind: InboxKind) -> WordKind {
    match kind {
        InboxKind::ViewQuestion => WordKind::View,
        InboxKind::VersionRelease | InboxKind::RollbackMessage => WordKind::Version,
        InboxKind::SecurityLoosening => WordKind::SecurityBan,
        InboxKind::SecurityPermission => WordKind::PermissionAnswer,
        InboxKind::PlanItemChange => WordKind::PlanItem,
        InboxKind::StackChoice => WordKind::Stack,
        InboxKind::CenterQuestion => WordKind::CenterAnswer,
        InboxKind::DeviceNeeded => WordKind::DeviceAdmission,
    }
}

/// Items of all projects, in insertion order.
#[derive(Debug, Default)]
pub struct Inbox {
    items: Vec<InboxItem>,
}

impl Inbox {
    pub fn add(&mut self, item: InboxItem) -> Result<(), InboxError> {
        if self.items.iter().any(|i| i.id == item.id) {
            return Err(InboxError::DuplicateId);
        }
        self.items.push(item);
        Ok(())
    }

    /// Open items of all projects; each item carries its project name.
    pub fn open_items(&self) -> Vec<&InboxItem> {
        self.items.iter().filter(|i| i.state == ItemState::Open).collect()
    }

    pub fn open_count(&self) -> usize {
        self.open_items().len()
    }

    /// The header line of the inbox (R-017).
    pub fn header(&self) -> String {
        format!("Waiting for you: {}", self.open_count())
    }

    pub fn by_project(&self, name: &str) -> Vec<&InboxItem> {
        self.open_items().into_iter().filter(|i| i.project == name).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("option {i}")).collect()
    }

    #[test]
    fn nine_kinds_in_two_projects() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        for project in ["p1", "p2"] {
            for kind in InboxKind::all() {
                let id = format!("{project}-{}", kind.machine_name());
                let item = match kind {
                    InboxKind::ViewQuestion => InboxItem::question(&id, project, "t", opts(2), 0, None)?,
                    InboxKind::PlanItemChange => InboxItem::plan_item(&id, project, "t", PlanChange::Defer),
                    _ => InboxItem::new(&id, project, kind, "t")?,
                };
                inbox.add(item)?;
            }
        }
        let open = inbox.open_items();
        assert_eq!((inbox.open_count(), open.len()), (18, 18));
        assert_eq!(open.iter().filter(|i| i.project == "p1").count(), 9);
        assert_eq!(inbox.header(), "Waiting for you: 18");
        let second = inbox.by_project("p2");
        assert_eq!(second.len(), 9);
        assert!(second.iter().all(|i| i.project == "p2"));
        assert!(inbox.by_project("none").is_empty());
        Ok(())
    }

    #[test]
    fn duplicate_id_is_rejected() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        inbox.add(InboxItem::new("a", "p1", InboxKind::DeviceNeeded, "t")?)?;
        let again = InboxItem::new("a", "p2", InboxKind::StackChoice, "t")?;
        assert_eq!(inbox.add(again), Err(InboxError::DuplicateId));
        assert_eq!(inbox.open_count(), 1);
        Ok(())
    }

    #[test]
    fn question_needs_two_or_three_options() -> Result<(), InboxError> {
        for n in [1, 4] {
            let made = InboxItem::question("a", "p", "t", opts(n), 0, None);
            assert_eq!(made.err(), Some(InboxError::OptionCount));
        }
        let made = InboxItem::question("a", "p", "t", opts(2), 2, None);
        assert_eq!(made.err(), Some(InboxError::RecommendationOutside));
        let ok = InboxItem::question("a", "p", "t", opts(3), 1, Some("U-9".into()))?;
        assert_eq!((ok.recommended, ok.waits_unit.as_deref()), (Some(1), Some("U-9")));
        Ok(())
    }

    #[test]
    fn kinds_with_data_refuse_plain_new() {
        for kind in [InboxKind::ViewQuestion, InboxKind::PlanItemChange] {
            assert_eq!(
                InboxItem::new("a", "p", kind, "t").err(),
                Some(InboxError::KindNeedsData)
            );
        }
    }

    #[test]
    fn plan_item_carries_its_change() {
        let item = InboxItem::plan_item("a", "p", "t", PlanChange::Withdraw);
        assert_eq!(item.kind, InboxKind::PlanItemChange);
        assert_eq!(item.plan_change, Some(PlanChange::Withdraw));
    }

    #[test]
    fn open_items_keep_insertion_order() -> Result<(), InboxError> {
        let mut inbox = Inbox::default();
        for id in ["c", "a", "b"] {
            inbox.add(InboxItem::new(id, "p", InboxKind::StackChoice, "t")?)?;
        }
        let ids: Vec<&str> = inbox.open_items().iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
        Ok(())
    }

    #[test]
    fn word_kind_for_all_nine() {
        use WordKind::*;
        let expected = [
            View,
            Version,
            SecurityBan,
            PermissionAnswer,
            PlanItem,
            Stack,
            CenterAnswer,
            DeviceAdmission,
            Version,
        ];
        assert_eq!(InboxKind::all().map(word_kind_for), expected);
    }
}
