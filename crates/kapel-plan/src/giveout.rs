//! Give-out check: the conditions a unit must meet before it is given out (R-037).

use crate::PlanFile;
use kapel_model::UnitStatus;
use std::collections::HashMap;

/// The eight conditions of R-037, in the order they are reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Condition {
    Size,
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
    let limit = plan.settings.unit_size_limit;
    let checks = [
        (
            Condition::Size,
            u.size > limit,
            format!("Unit {unit_id} size {} is above the limit {limit}.", u.size),
        ),
        (
            Condition::FileList,
            u.files.is_empty(),
            format!("Unit {unit_id} has no list of files."),
        ),
        (
            Condition::Check,
            u.check.trim().is_empty(),
            format!("Unit {unit_id} has no way of checking."),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_plan;

    fn plan(edit: (&str, &str)) -> PlanFile {
        let text = "wave = 1\nitem = [{ id = \"P-1\", title = \"t\", parent = [\"R-1\"], wave = 1 }]\n\
             unit = [{ id = \"U-1\", item = \"P-1\", title = \"t\", files = [\"a.rs\"], size = 50, check = \"cargo test\", what = \"w\" }]";
        parse_plan(&text.replace(edit.0, edit.1)).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn facts() -> GiveOutFacts {
        GiveOutFacts {
            env_version_checked: true,
            ..GiveOutFacts::default()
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
        assert_eq!(chk(plan(("[\"a.rs\"]", "[]")), facts()), one(Condition::FileList));
        assert_eq!(chk(plan(("\"cargo test\"", "\"  \"")), facts()), one(Condition::Check));
        assert_eq!(chk(plan(("", "")), GiveOutFacts::default()), one(Condition::EnvVersion));
    }

    #[test]
    fn violations_come_in_enum_order_with_reasons() {
        let p = plan(("files = [\"a.rs\"], size = 50", "files = [], size = 500"));
        let err = give_out_check(&p, "U-1", &GiveOutFacts::default())
            .err()
            .unwrap_or_default();
        let want = [Condition::Size, Condition::FileList, Condition::EnvVersion].map(RefusalKind::Condition);
        assert_eq!(err.iter().map(|r| r.kind).collect::<Vec<_>>(), want.to_vec());
        assert!(err[0].reason.contains("U-1") && err[0].reason.contains("500"));
    }

    #[test]
    fn unknown_unit_is_refused() {
        let got = kinds(give_out_check(&plan(("", "")), "U-9", &facts()));
        assert_eq!(got, vec![RefusalKind::UnknownUnit]);
    }

    #[test]
    fn names_are_pinned() {
        let names = [
            Condition::Size,
            Condition::FileList,
            Condition::OwnBase,
            Condition::Check,
            Condition::RequirementLink,
            Condition::ContractOrStub,
            Condition::Unclear,
            Condition::EnvVersion,
        ]
        .map(Condition::as_str);
        let want = [
            "size",
            "file_list",
            "own_base",
            "check",
            "requirement_link",
            "contract_or_stub",
            "unclear",
            "env_version",
        ];
        assert_eq!(names, want);
    }
}
