//! Run kinds and strict requirements (R-065, R-069).

use serde::{Deserialize, Serialize};

/// Run number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct RunId(pub u64);

/// Project the run belongs to.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ProjectId(pub String);

/// Kind of run; the closed list. Unknown JSON values are rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    HoldsOtherWork,
    Short,
    Long,
}

/// Operating system a run needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Os {
    Linux,
    Windows,
    Macos,
}

/// What a run needs from a device. `device` is named by the center only (R-065).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Requirements {
    pub os: Option<Os>,
    pub programs: Vec<String>,
    pub min_memory_mb: u64,
    pub device: Option<String>,
}

/// Why a requirements document was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequirementError {
    /// A field that is not a known kind of requirement (R-069); carries the field name.
    Unknown { field: String },
    /// Any other malformed input, such as a bad value or broken JSON.
    Invalid(String),
}

impl Requirements {
    /// Strict parse: an unknown field is refused with its name; programs are sorted and deduplicated.
    pub fn from_json(text: &str) -> Result<Self, RequirementError> {
        if !text.trim_start().starts_with('{') {
            return Err(RequirementError::Invalid(
                "requirements must be a JSON object".to_owned(),
            ));
        }
        let mut req: Self = serde_json::from_str(text).map_err(|e| {
            let msg = e.to_string();
            match msg.strip_prefix("unknown field `").and_then(|r| r.split('`').next()) {
                Some(field) => RequirementError::Unknown {
                    field: field.to_owned(),
                },
                None => RequirementError::Invalid(msg),
            }
        })?;
        req.programs.sort();
        req.programs.dedup();
        Ok(req)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_requirement_is_refused_with_its_name() {
        let err = Requirements::from_json(r#"{"os":"linux","gpu":"big"}"#);
        assert_eq!(err, Err(RequirementError::Unknown { field: "gpu".into() }));
    }

    #[test]
    fn programs_are_sorted_and_deduplicated() {
        let req = Requirements::from_json(r#"{"programs":["git","cargo","git"],"min_memory_mb":5}"#);
        assert_eq!(req.map(|r| r.programs), Ok(vec!["cargo".to_owned(), "git".to_owned()]));
    }

    #[test]
    fn non_object_requirements_are_refused() {
        for text in ["[]", "[\"linux\"]", "null", "5"] {
            assert!(
                matches!(Requirements::from_json(text), Err(RequirementError::Invalid(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn duplicated_known_key_is_refused() {
        let err = Requirements::from_json(r#"{"os":"linux","os":"windows"}"#);
        assert!(matches!(err, Err(RequirementError::Invalid(_))));
    }

    #[test]
    fn run_kind_json_names_are_pinned() {
        let names: Vec<_> = [RunKind::HoldsOtherWork, RunKind::Short, RunKind::Long]
            .iter()
            .filter_map(|k| serde_json::to_string(k).ok())
            .collect();
        assert_eq!(names, ["\"holds_other_work\"", "\"short\"", "\"long\""]);
    }

    #[test]
    fn unknown_kind_or_os_is_an_error() {
        assert!(serde_json::from_str::<RunKind>("\"forever\"").is_err());
        assert!(matches!(
            Requirements::from_json(r#"{"os":"beos"}"#),
            Err(RequirementError::Invalid(_))
        ));
    }

    #[test]
    fn requirements_round_trip_through_json() {
        let req = Requirements {
            os: Some(Os::Macos),
            programs: vec!["cargo".into()],
            min_memory_mb: 512,
            device: Some("dev-1".into()),
        };
        let back = serde_json::to_string(&req)
            .map_err(|e| e.to_string())
            .and_then(|t| Requirements::from_json(&t).map_err(|e| format!("{e:?}")));
        assert_eq!(back, Ok(req));
    }
}
