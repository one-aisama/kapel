//! The two structure diagrams of a project, tied to a requirements baseline (R-030).

use serde::{Deserialize, Serialize};

/// One diagram as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagram {
    pub text: String,
    /// The requirements baseline version the diagram is tied to; set when the diagrams are made,
    /// after the base version step.
    pub baseline: Option<u32>,
}

/// Which of the two diagrams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagramKind {
    SystemInEnvironment,
    MajorParts,
}

/// The structure of a project: "system in the environment" and "major parts of the system".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Structure {
    pub system_in_environment: Option<Diagram>,
    pub major_parts: Option<Diagram>,
}

impl Structure {
    /// The diagrams that are absent or have a blank text.
    pub fn missing(&self) -> Vec<DiagramKind> {
        [
            (DiagramKind::SystemInEnvironment, &self.system_in_environment),
            (DiagramKind::MajorParts, &self.major_parts),
        ]
        .into_iter()
        .filter(|(_, diagram)| diagram.as_ref().is_none_or(|d| d.text.trim().is_empty()))
        .map(|(kind, _)| kind)
        .collect()
    }

    /// Ties every present diagram to the baseline version.
    pub fn tie(&mut self, baseline: u32) {
        for diagram in [&mut self.system_in_environment, &mut self.major_parts]
            .into_iter()
            .flatten()
        {
            diagram.baseline = Some(baseline);
        }
    }

    /// Whether both diagrams are present and tied to exactly this baseline version.
    pub fn tied_to(&self, baseline: u32) -> bool {
        [&self.system_in_environment, &self.major_parts]
            .into_iter()
            .all(|diagram| diagram.as_ref().is_some_and(|d| d.baseline == Some(baseline)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diagram(text: &str) -> Option<Diagram> {
        Some(Diagram {
            text: text.into(),
            baseline: None,
        })
    }

    fn both() -> Structure {
        Structure {
            system_in_environment: diagram("user -> system"),
            major_parts: diagram("core, store"),
        }
    }

    #[test]
    fn with_both_present_nothing_is_missing() {
        assert_eq!(both().missing(), []);
    }

    #[test]
    fn each_absent_or_blank_diagram_is_missing() {
        use DiagramKind::{MajorParts, SystemInEnvironment};
        for spoiled in [None, diagram(" \n")] {
            let mut told = both();
            told.system_in_environment = spoiled.clone();
            assert_eq!(told.missing(), [SystemInEnvironment]);
            let mut told = both();
            told.major_parts = spoiled;
            assert_eq!(told.missing(), [MajorParts]);
        }
        assert_eq!(Structure::default().missing(), [SystemInEnvironment, MajorParts]);
    }

    #[test]
    fn after_tie_both_are_tied_to_that_number_only() {
        let mut told = both();
        assert!(!told.tied_to(3));
        told.tie(3);
        assert!(told.tied_to(3));
        assert!(!told.tied_to(4));
    }

    #[test]
    fn one_present_diagram_is_tied_but_the_structure_is_not() {
        let mut told = Structure {
            major_parts: None,
            ..both()
        };
        told.tie(3);
        assert_eq!(told.system_in_environment.as_ref().and_then(|d| d.baseline), Some(3));
        assert!(!told.tied_to(3));
    }
}
