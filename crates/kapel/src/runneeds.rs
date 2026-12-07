//! The kind of a run, read strictly from the closed list, and the needs of a unit (R-065, R-067, R-069).

use crate::localos::local_os;
use kapel_device::Os;
use kapel_plan::PlanFile;
use kapel_runs::run::{Os as RunOs, Requirements, RunKind};
use serde_json::Value;

/// The run kind of this name, from the closed list; `None` for any other name.
pub fn kind_of(name: &str) -> Option<RunKind> {
    serde_json::from_value(Value::String(name.to_owned())).ok()
}

/// What a run of the unit needs by the plan; the default when the plan names nothing readable (R-067).
pub fn needs_of(plan: &PlanFile, unit: &str) -> Requirements {
    let planned = plan.units.iter().find(|u| u.id == unit);
    let text = planned.and_then(|u| u.needs.as_deref());
    text.and_then(|text| Requirements::from_json(text).ok())
        .unwrap_or_default()
}

/// What a further try of a merge gate needs: `needs`, on the operating system of this device (R-067).
pub fn on_local_os(needs: Requirements) -> Requirements {
    let os = match local_os() {
        Os::Linux => RunOs::Linux,
        Os::Windows => RunOs::Windows,
        Os::Macos => RunOs::Macos,
    };
    Requirements { os: Some(os), ..needs }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_the_closed_list_gives_its_kind() {
        assert_eq!(kind_of("long"), Some(RunKind::Long));
    }

    #[test]
    fn a_name_outside_the_closed_list_gives_none() {
        assert_eq!(kind_of("forever"), None);
    }

    #[test]
    fn the_needs_of_a_unit_are_read_and_are_the_default_without_them() -> Result<(), kapel_plan::PlanError> {
        let plan = kapel_plan::parse_plan(
            r#"
wave = 1
[[unit]]
id = "U-1"
item = "P-1"
title = "t"
files = []
size = 1
what = "w"
needs = '{"programs":["cc"]}'
[[unit]]
id = "U-2"
item = "P-1"
title = "t"
files = []
size = 1
what = "w"
needs = "much"
"#,
        )?;
        assert_eq!(needs_of(&plan, "U-1").programs, ["cc"]);
        for unit in ["U-2", "U-3"] {
            assert_eq!(needs_of(&plan, unit), Requirements::default());
        }
        let retry = on_local_os(needs_of(&plan, "U-1"));
        assert!(retry.os.is_some());
        assert_eq!(retry.programs, ["cc"]);
        Ok(())
    }
}
