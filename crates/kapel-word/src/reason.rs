//! The four reasons to call the owner, the triggers that raise them and a call counter (R-018).

use crate::inbox_kind::InboxKind;
use std::collections::HashMap;

/// The only occasions on which the center may call the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallReason {
    ProductView,
    Money,
    DataOrSecurityRisk,
    ProductRelease,
}

/// Events the center's analysis can raise, as plain data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trigger {
    UnitStuck {
        unit: String,
    },
    UnclearView {
        unit: String,
    },
    StackChoice,
    MoneySpend,
    /// `loosens_ban` is true when the risk is the loosening of a security ban.
    SecurityRisk {
        loosens_ban: bool,
    },
    DataRisk,
    VersionForUsers {
        version: String,
    },
    PlanItemWithOwnerView {
        item: String,
    },
    DeviceNeeded,
    RollbackNotice,
    PermissionSecurityAsk,
    CenterAsks {
        reason: Option<CallReason>,
    },
}

/// The reason a trigger calls the owner, if any.
///
/// Assumption of the planner: `DeviceNeeded` and `RollbackNotice` are not one of the four
/// reasons (data or security risk would be wrong for them), so they give `None` and are
/// handled as plain notices by the inbox unit.
pub fn classify(trigger: &Trigger) -> Option<CallReason> {
    match trigger {
        Trigger::UnitStuck { .. } | Trigger::DeviceNeeded | Trigger::RollbackNotice => None,
        Trigger::UnclearView { .. } | Trigger::StackChoice | Trigger::PlanItemWithOwnerView { .. } => {
            Some(CallReason::ProductView)
        }
        Trigger::MoneySpend => Some(CallReason::Money),
        Trigger::SecurityRisk { .. } | Trigger::DataRisk | Trigger::PermissionSecurityAsk => {
            Some(CallReason::DataOrSecurityRisk)
        }
        Trigger::VersionForUsers { .. } => Some(CallReason::ProductRelease),
        Trigger::CenterAsks { reason } => *reason,
    }
}

/// The inbox kind a trigger produces, if any.
pub fn inbox_kind_for(trigger: &Trigger) -> Option<InboxKind> {
    match trigger {
        Trigger::UnitStuck { .. } => None,
        Trigger::MoneySpend | Trigger::DataRisk => Some(InboxKind::CenterQuestion),
        Trigger::SecurityRisk { loosens_ban } => Some(if *loosens_ban {
            InboxKind::SecurityLoosening
        } else {
            InboxKind::CenterQuestion
        }),
        Trigger::UnclearView { .. } => Some(InboxKind::ViewQuestion),
        Trigger::StackChoice => Some(InboxKind::StackChoice),
        Trigger::VersionForUsers { .. } => Some(InboxKind::VersionRelease),
        Trigger::PlanItemWithOwnerView { .. } => Some(InboxKind::PlanItemChange),
        Trigger::DeviceNeeded => Some(InboxKind::DeviceNeeded),
        Trigger::RollbackNotice => Some(InboxKind::RollbackMessage),
        Trigger::PermissionSecurityAsk => Some(InboxKind::SecurityPermission),
        Trigger::CenterAsks { reason } => reason.map(|_| InboxKind::CenterQuestion),
    }
}

/// The inbox kind and the carried call reason; a call without its own kind is a center question.
pub fn inbox_entry_for(trigger: &Trigger) -> Option<(InboxKind, Option<CallReason>)> {
    inbox_kind_for(trigger).map(|kind| (kind, classify(trigger)))
}

/// Counts calls per reason (R-006: the center's questions are counted by a metric).
#[derive(Debug, Default)]
pub struct CallCounter {
    counts: HashMap<CallReason, u64>,
}

impl CallCounter {
    pub fn record(&mut self, reason: CallReason) {
        *self.counts.entry(reason).or_insert(0) += 1;
    }

    pub fn count(&self, reason: CallReason) -> u64 {
        self.counts.get(&reason).copied().unwrap_or(0)
    }

    pub fn total(&self) -> u64 {
        self.counts.values().sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit() -> String {
        "U-1".into()
    }

    #[test]
    fn stuck_unit_gives_nothing() {
        let t = Trigger::UnitStuck { unit: unit() };
        assert_eq!((classify(&t), inbox_kind_for(&t)), (None, None));
    }

    #[test]
    fn security_and_stack_make_calls() {
        let risk = Trigger::SecurityRisk { loosens_ban: true };
        assert_eq!(classify(&risk), Some(CallReason::DataOrSecurityRisk));
        assert_eq!(inbox_kind_for(&risk), Some(InboxKind::SecurityLoosening));
        let plain = Trigger::SecurityRisk { loosens_ban: false };
        assert_eq!(classify(&plain), Some(CallReason::DataOrSecurityRisk));
        assert_eq!(inbox_kind_for(&plain), Some(InboxKind::CenterQuestion));
        assert_eq!(classify(&Trigger::StackChoice), Some(CallReason::ProductView));
        assert_eq!(inbox_kind_for(&Trigger::StackChoice), Some(InboxKind::StackChoice));
    }

    #[test]
    fn all_four_reasons_are_reachable() {
        let version = Trigger::VersionForUsers { version: "v1".into() };
        let reached = [
            classify(&Trigger::UnclearView { unit: unit() }),
            classify(&Trigger::MoneySpend),
            classify(&Trigger::DataRisk),
            classify(&version),
        ];
        let all = [
            CallReason::ProductView,
            CallReason::Money,
            CallReason::DataOrSecurityRisk,
            CallReason::ProductRelease,
        ];
        assert_eq!(reached, all.map(Some));
        assert_eq!(inbox_kind_for(&version), Some(InboxKind::VersionRelease));
    }

    #[test]
    fn center_asks_needs_one_of_the_four() {
        let none = Trigger::CenterAsks { reason: None };
        assert_eq!(classify(&none), None);
        let some = Trigger::CenterAsks {
            reason: Some(CallReason::Money),
        };
        assert_eq!(classify(&some), Some(CallReason::Money));
        assert_eq!(inbox_kind_for(&some), Some(InboxKind::CenterQuestion));
        assert_eq!(inbox_kind_for(&none), None);
    }

    #[test]
    fn calls_without_own_kind_become_center_questions() {
        let plain = Trigger::SecurityRisk { loosens_ban: false };
        let cases = [
            (Trigger::MoneySpend, CallReason::Money),
            (Trigger::DataRisk, CallReason::DataOrSecurityRisk),
            (plain, CallReason::DataOrSecurityRisk),
        ];
        for (t, reason) in cases {
            assert_eq!(
                inbox_entry_for(&t),
                Some((InboxKind::CenterQuestion, Some(reason)))
            );
        }
        assert_eq!(inbox_entry_for(&Trigger::UnitStuck { unit: unit() }), None);
        assert_eq!(
            inbox_entry_for(&Trigger::DeviceNeeded),
            Some((InboxKind::DeviceNeeded, None))
        );
        let no_reason = Trigger::CenterAsks { reason: None };
        assert_eq!(inbox_entry_for(&no_reason), None);
    }

    #[test]
    fn plan_item_and_permission_triggers() {
        let plan = Trigger::PlanItemWithOwnerView { item: "I-1".into() };
        assert_eq!(classify(&plan), Some(CallReason::ProductView));
        assert_eq!(inbox_kind_for(&plan), Some(InboxKind::PlanItemChange));
        let ask = Trigger::PermissionSecurityAsk;
        assert_eq!(classify(&ask), Some(CallReason::DataOrSecurityRisk));
        assert_eq!(inbox_kind_for(&ask), Some(InboxKind::SecurityPermission));
    }

    #[test]
    fn notices_are_not_calls() {
        assert_eq!(classify(&Trigger::DeviceNeeded), None);
        assert_eq!(
            inbox_kind_for(&Trigger::RollbackNotice),
            Some(InboxKind::RollbackMessage)
        );
        assert_eq!(inbox_kind_for(&Trigger::DeviceNeeded), Some(InboxKind::DeviceNeeded));
    }

    #[test]
    fn counter_counts_per_reason() {
        let mut c = CallCounter::default();
        c.record(CallReason::Money);
        c.record(CallReason::Money);
        c.record(CallReason::ProductRelease);
        assert_eq!((c.count(CallReason::Money), c.count(CallReason::ProductView)), (2, 0));
        assert_eq!(c.total(), 3);
    }
}
