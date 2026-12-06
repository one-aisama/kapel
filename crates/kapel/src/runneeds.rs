//! The kind of a run, read strictly from the closed list (R-065, R-069).

use kapel_runs::run::RunKind;
use serde_json::Value;

/// The run kind of this name, from the closed list; `None` for any other name.
pub fn kind_of(name: &str) -> Option<RunKind> {
    serde_json::from_value(Value::String(name.to_owned())).ok()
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
}
