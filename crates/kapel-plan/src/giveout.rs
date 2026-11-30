//! Give-out check: the conditions a unit must meet before it is given out (R-037).

use crate::{CutKind, PlanFile, StopPlan};
use kapel_model::UnitStatus;
use std::collections::HashMap;

/// The nine conditions of R-037, in the order they are reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    Size,
    OwnSizeLimit,
    FileList,
    OwnBase,
    Check,
    RequirementLink,
    ContractOrStub,
    Unclear,
    EnvVersion,
}

impl Condition {
    /// Stable name for the journal.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Size => "size",
            Self::OwnSizeLimit => "own_size_limit",
            Self::FileList => "file_list",
            Self::OwnBase => "own_base",
            Self::Check => "check",
            Self::RequirementLink => "requirement_link",
            Self::ContractOrStub => "contract_or_stub",
            Self::Unclear => "unclear",
            Self::EnvVersion => "env_version",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefusalKind {
    Condition(Condition),
    UnknownUnit,
    UsageThreshold,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub kind: RefusalKind,
    pub reason: String,
}

/// What the plan cannot know.
#[derive(Debug, Clone, Default)]
pub struct GiveOutFacts {
    pub statuses: HashMap<String, UnitStatus>,
    /// Tip of the main branch the unit starts from.
    pub base_tip: Option<String>,
    pub env_version_checked: bool,
    pub known_requirements: Vec<String>,
}

/// Check the conditions; every violated one is returned, in order. Writes nothing.
pub fn give_out_check(plan: &PlanFile, unit_id: &str, facts: &GiveOutFacts) -> Result<(), Vec<Refusal>> {
    let Some(u) = plan.units.iter().find(|u| u.id == unit_id) else {
        let reason = format!("Unit {unit_id} is not in the plan.");
        return Err(vec![Refusal {
            kind: RefusalKind::UnknownUnit,
            reason,
        }]);
    };
    let item = plan.items.iter().find(|i| i.id == u.item);
    let limit = plan.settings.unit_size_limit;
    let unfinished = u
        .deps
        .iter()
        .find(|d| facts.statuses.get(*d) != Some(&UnitStatus::Done));
    let linked = item.is_some_and(|i| i.parent.iter().any(|p| facts.known_requirements.contains(p)));
    let bare = u.contract.as_deref().is_none_or(|c| c.trim().is_empty());
    let own_base = match (&facts.base_tip, unfinished) {
        (_, Some(d)) => Some(format!("Unit {unit_id} depends on {d}, which is not done.")),
        (None, None) => Some(format!("Unit {unit_id} has no base tip to start from.")),
        _ => None,
    };
    let checks = [
        (
            Condition::Size,
            u.size > limit,
            format!("Unit {unit_id} size {} is above the limit {limit}.", u.size),
        ),
        (
            Condition::OwnSizeLimit,
            u.size_limit.is_some(),
            format!("Unit {unit_id} has its own size limit; a unit never gets one."),
        ),
        (
            Condition::FileList,
            u.files.is_empty(),
            format!("Unit {unit_id} has no list of files."),
        ),
        (Condition::OwnBase, own_base.is_some(), own_base.unwrap_or_default()),
        (
            Condition::Check,
            u.check.trim().is_empty(),
            format!("Unit {unit_id} has no way of checking."),
        ),
        (
            Condition::RequirementLink,
            !linked,
            format!("Unit {unit_id} has no link to a known requirement."),
        ),
        (
            Condition::ContractOrStub,
            u.cut == CutKind::Horizontal && bare,
            format!("Horizontal unit {unit_id} names no contract or stub."),
        ),
        (
            Condition::Unclear,
            item.is_some_and(|i| i.unclear),
            format!("Item {} of unit {unit_id} is marked unclear.", u.item),
        ),
        (
            Condition::EnvVersion,
            !facts.env_version_checked,
            format!("Environment package version for unit {unit_id} is not checked."),
        ),
    ];
    let refusals: Vec<Refusal> = checks
        .into_iter()
        .filter(|(_, bad, _)| *bad)
        .map(|(c, _, reason)| Refusal {
            kind: RefusalKind::Condition(c),
            reason,
        })
        .collect();
    if refusals.is_empty() { Ok(()) } else { Err(refusals) }
}

/// Like `give_out_check`, but a stop plan refuses first: usage reached the threshold (R-039).
pub fn give_out_check_with_usage(
    plan: &PlanFile,
    unit_id: &str,
    facts: &GiveOutFacts,
    stop: &StopPlan,
) -> Result<(), Vec<Refusal>> {
    let ordinary = give_out_check(plan, unit_id, facts);
    if !stop.refuse_give_out {
        return ordinary;
    }
    let mut refusals = vec![Refusal {
        kind: RefusalKind::UsageThreshold,
        reason: format!("Usage reached the stop threshold: unit {unit_id} is not given out."),
    }];
    refusals.extend(ordinary.err().unwrap_or_default());
    Err(refusals)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{UsageDecision, parse_plan, stop_plan};

    fn plan(edit: (&str, &str)) -> PlanFile {
        let text = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n\
             unit = [{ id = \"U-1\", item = \"P-1\", title = \"t\", files = [\"a.rs\"], size = 50, check = \"cargo test\", what = \"w\", deps = [\"U-0\"] }]";
        parse_plan(&text.replace(edit.0, edit.1)).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn facts() -> GiveOutFacts {
        GiveOutFacts {
            statuses: HashMap::from([("U-0".to_string(), UnitStatus::Done)]),
            base_tip: Some("abc".into()),
            env_version_checked: true,
            known_requirements: vec!["R-1".into()],
        }
    }

    fn kinds(r: Result<(), Vec<Refusal>>) -> Vec<RefusalKind> {
        r.err().unwrap_or_default().iter().map(|x| x.kind).collect()
    }

    fn one(c: Condition) -> Vec<RefusalKind> {
        vec![RefusalKind::Condition(c)]
    }

    #[test]
    fn valid_unit_passes() {
        assert_eq!(give_out_check(&plan(("", "")), "U-1", &facts()), Ok(()));
    }

    #[test]
    fn each_condition_alone_is_refused() {
        let chk = |p: PlanFile, f: GiveOutFacts| kinds(give_out_check(&p, "U-1", &f));
        assert_eq!(chk(plan(("size = 50", "size = 500")), facts()), one(Condition::Size));
        let own = plan(("size = 50,", "size = 50, size_limit = 120,"));
        assert_eq!(chk(own, facts()), one(Condition::OwnSizeLimit));
        assert_eq!(chk(plan(("[\"a.rs\"]", "[]")), facts()), one(Condition::FileList));
        assert_eq!(chk(plan(("\"cargo test\"", "\"  \"")), facts()), one(Condition::Check));
        let mut f = facts();
        f.statuses.clear();
        assert_eq!(chk(plan(("", "")), f), one(Condition::OwnBase));
        let f = GiveOutFacts {
            base_tip: None,
            ..facts()
        };
        assert_eq!(chk(plan(("", "")), f), one(Condition::OwnBase));
        let f = GiveOutFacts {
            known_requirements: vec![],
            ..facts()
        };
        assert_eq!(chk(plan(("", "")), f), one(Condition::RequirementLink));
        let horizontal = plan(("what = \"w\"", "what = \"w\", cut = \"horizontal\""));
        assert_eq!(chk(horizontal, facts()), one(Condition::ContractOrStub));
        let blank = plan(("what = \"w\"", "what = \"w\", cut = \"horizontal\", contract = \"  \""));
        assert_eq!(chk(blank, facts()), one(Condition::ContractOrStub));
        let unclear = plan(("wave = 1 }", "wave = 1, unclear = true }"));
        assert_eq!(chk(unclear, facts()), one(Condition::Unclear));
        let f = GiveOutFacts {
            env_version_checked: false,
            ..facts()
        };
        assert_eq!(chk(plan(("", "")), f), one(Condition::EnvVersion));
    }

    #[test]
    fn own_base_names_first_unfinished_dependency() {
        let p = plan(("deps = [\"U-0\"]", "deps = [\"U-0\", \"U-2\", \"U-3\"]"));
        let mut f = facts();
        f.statuses.insert("U-2".into(), UnitStatus::Merged);
        let err = give_out_check(&p, "U-1", &f).err().unwrap_or_default();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].kind, RefusalKind::Condition(Condition::OwnBase));
        assert!(err[0].reason.contains("U-2") && !err[0].reason.contains("U-3"));
    }

    #[test]
    fn unknown_unit_is_refused() {
        let got = kinds(give_out_check(&plan(("", "")), "U-9", &facts()));
        assert_eq!(got, vec![RefusalKind::UnknownUnit]);
    }

    #[test]
    fn two_violations_come_in_order_and_cuts_pass() {
        let p = plan(("files = [\"a.rs\"]", "files = []"));
        let p = PlanFile {
            items: plan(("wave = 1 }", "wave = 1, unclear = true }")).items,
            ..p
        };
        let got = kinds(give_out_check(&p, "U-1", &facts()));
        assert_eq!(
            got,
            [Condition::FileList, Condition::Unclear].map(RefusalKind::Condition)
        );
        for cut in ["chained", "vertical"] {
            let p = plan(("what = \"w\"", &format!("what = \"w\", cut = \"{cut}\"")));
            assert_eq!(give_out_check(&p, "U-1", &facts()), Ok(()));
        }
    }

    #[test]
    fn horizontal_with_contract_and_cleared_unclear_pass() {
        let p = plan(("what = \"w\"", "what = \"w\", cut = \"horizontal\", contract = \"c\""));
        assert_eq!(give_out_check(&p, "U-1", &facts()), Ok(()));
        let unclear = plan(("wave = 1 }", "wave = 1, unclear = true }"));
        assert!(give_out_check(&unclear, "U-1", &facts()).is_err());
        assert_eq!(give_out_check(&plan(("", "")), "U-1", &facts()), Ok(()));
    }

    #[test]
    fn size_boundary_follows_the_settings_limit() {
        let at = plan(("wave = 1\nitem", "wave = 1\nsettings = { unit_size_limit = 50 }\nitem"));
        assert_eq!(give_out_check(&at, "U-1", &facts()), Ok(()));
        let over = plan(("wave = 1\nitem", "wave = 1\nsettings = { unit_size_limit = 49 }\nitem"));
        assert_eq!(kinds(give_out_check(&over, "U-1", &facts())), one(Condition::Size));
    }

    #[test]
    fn order_with_check_blank_and_reasons_name_the_unit() {
        let p = plan((
            "files = [\"a.rs\"], size = 50, check = \"cargo test\"",
            "files = [], size = 500, check = \"\"",
        ));
        let off = GiveOutFacts {
            env_version_checked: false,
            ..facts()
        };
        let err = give_out_check(&p, "U-1", &off).err().unwrap_or_default();
        let want = [
            Condition::Size,
            Condition::FileList,
            Condition::Check,
            Condition::EnvVersion,
        ];
        assert_eq!(
            err.iter().map(|r| r.kind).collect::<Vec<_>>(),
            want.map(RefusalKind::Condition)
        );
        assert!(err.iter().all(|r| r.reason.contains("U-1")));
        assert!(err[0].reason.contains("500"));
        let unknown = give_out_check(&p, "U-9", &facts()).err().unwrap_or_default();
        assert!(unknown[0].reason.contains("U-9"));
    }

    #[test]
    fn own_size_limit_reason_names_the_unit() {
        let own = plan(("size = 50,", "size = 50, size_limit = 120,"));
        let err = give_out_check(&own, "U-1", &facts()).err().unwrap_or_default();
        assert_eq!(err.len(), 1);
        assert_eq!(err[0].reason, "Unit U-1 has its own size limit; a unit never gets one.");
        assert_eq!(give_out_check(&plan(("", "")), "U-1", &facts()), Ok(()));
    }

    #[test]
    fn names_are_pinned() {
        let all = [
            Condition::Size,
            Condition::OwnSizeLimit,
            Condition::FileList,
            Condition::OwnBase,
            Condition::Check,
            Condition::RequirementLink,
            Condition::ContractOrStub,
            Condition::Unclear,
            Condition::EnvVersion,
        ];
        let want = [
            "size",
            "own_size_limit",
            "file_list",
            "own_base",
            "check",
            "requirement_link",
            "contract_or_stub",
            "unclear",
            "env_version",
        ];
        assert_eq!(all.map(Condition::as_str), want);
    }

    #[test]
    fn proceed_plan_equals_plain_check() {
        let go = stop_plan(UsageDecision::Proceed, &[]);
        let good = plan(("", ""));
        assert_eq!(
            give_out_check_with_usage(&good, "U-1", &facts(), &go),
            give_out_check(&good, "U-1", &facts())
        );
        let bad = plan(("size = 50", "size = 500"));
        assert_eq!(
            give_out_check_with_usage(&bad, "U-1", &facts(), &go),
            give_out_check(&bad, "U-1", &facts())
        );
    }

    #[test]
    fn stop_plan_refuses_a_good_unit() {
        let stop = stop_plan(UsageDecision::Stop, &[]);
        let got = give_out_check_with_usage(&plan(("", "")), "U-1", &facts(), &stop);
        assert_eq!(kinds(got), vec![RefusalKind::UsageThreshold]);
    }

    #[test]
    fn stop_plan_lists_threshold_before_other_refusals() {
        let stop = stop_plan(UsageDecision::Stop, &[]);
        let got = give_out_check_with_usage(&plan(("size = 50", "size = 500")), "U-1", &facts(), &stop);
        assert_eq!(
            kinds(got),
            vec![RefusalKind::UsageThreshold, RefusalKind::Condition(Condition::Size)]
        );
    }
}
