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

/// What a run of the unit needs by the plan.
pub fn needs_of(plan: &PlanFile, unit: &str) -> Requirements {
    let planned = plan.units.iter().find(|u| u.id == unit);
    needs_from(planned.and_then(|u| u.needs.as_deref()))
}

/// The needs written in this text of a planned unit; the default when it is absent or unreadable (R-067).
pub fn needs_from(text: Option<&str>) -> Requirements {
    text.and_then(|text| Requirements::from_json(text).ok())
        .unwrap_or_default()
}

/// What a try of a run that covers `units` needs: the programs of all of them and the largest memory, on
/// the operating system of this device; the first named device stays (R-067).
pub fn needs_of_all<'a>(plan: &PlanFile, units: impl IntoIterator<Item = &'a String>) -> Requirements {
    let each = units.into_iter().map(|unit| needs_of(plan, unit));
    let mut all = each.fold(Requirements::default(), |mut all, needs| {
        all.programs.extend(needs.programs);
        all.min_memory_mb = all.min_memory_mb.max(needs.min_memory_mb);
        all.device = all.device.or(needs.device);
        all
    });
    all.programs.sort();
    all.programs.dedup();
    on_local_os(all)
}

/// What a further try of a gate needs: `needs`, on the operating system of this device (R-067).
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

    #[test]
    fn a_needs_text_is_parsed_and_is_the_default_when_absent_or_unreadable() {
        assert_eq!(needs_from(Some(r#"{"programs":["cc"]}"#)).programs, ["cc"]);
        for text in [None, Some("much")] {
            assert_eq!(needs_from(text), Requirements::default());
        }
    }

    #[test]
    fn the_needs_of_two_units_are_joined_and_are_the_default_without_them() -> Result<(), kapel_plan::PlanError> {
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
needs = '{"os":"windows","programs":["cc"],"min_memory_mb":2048}'
[[unit]]
id = "U-2"
item = "P-1"
title = "t"
files = []
size = 1
what = "w"
needs = '{"os":"macos","programs":["node","cc"],"min_memory_mb":512}'
"#,
        )?;
        let all = needs_of_all(&plan, &["U-1".to_owned(), "U-2".to_owned()]);
        assert_eq!(all.programs, ["cc", "node"]);
        assert_eq!(all.min_memory_mb, 2048);
        assert_eq!(all.os, on_local_os(Requirements::default()).os);
        let none = needs_of_all(&plan, &["U-3".to_owned()]);
        assert_eq!(none, on_local_os(Requirements::default()));
        Ok(())
    }
}
