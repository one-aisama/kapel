//! A new view of the owner as the center records it (R-046).

use kapel_model::Role;

/// Why a new view was not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotCenter,
    EmptyId,
    EmptyText,
    EmptyRetelling,
    NoRequirements,
}

/// A new view as the center recorded it; only [`ViewRecord::new`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewRecord {
    id: String,
    text: String,
    retelling: String,
    requirements: Vec<u16>,
}

impl ViewRecord {
    pub fn new(role: Role, id: &str, text: &str, retelling: &str, requirements: &[u16]) -> Result<Self, Refusal> {
        if role != Role::Center {
            return Err(Refusal::NotCenter);
        }
        let blank = |value: &str| value.trim().is_empty();
        if blank(id) {
            return Err(Refusal::EmptyId);
        }
        if blank(text) {
            return Err(Refusal::EmptyText);
        }
        if blank(retelling) {
            return Err(Refusal::EmptyRetelling);
        }
        if requirements.is_empty() {
            return Err(Refusal::NoRequirements);
        }
        Ok(ViewRecord {
            id: id.into(),
            text: text.into(),
            retelling: retelling.into(),
            requirements: requirements.to_vec(),
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn retelling(&self) -> &str {
        &self.retelling
    }

    pub fn requirements(&self) -> &[u16] {
        &self.requirements
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_center_records_a_view() {
        for role in [Role::Executor, Role::Reviewer, Role::Program, Role::Owner] {
            let made = ViewRecord::new(role, "V-1", "new view", "retold", &[46]);
            assert_eq!(made, Err(Refusal::NotCenter));
        }
    }

    #[test]
    fn every_empty_field_is_refused() {
        let make = |id, text, retelling, links| ViewRecord::new(Role::Center, id, text, retelling, links);
        assert_eq!(make(" ", "t", "r", &[1]), Err(Refusal::EmptyId));
        assert_eq!(make("V-1", "", "r", &[1]), Err(Refusal::EmptyText));
        assert_eq!(make("V-1", "t", "\n", &[1]), Err(Refusal::EmptyRetelling));
        assert_eq!(make("V-1", "t", "r", &[]), Err(Refusal::NoRequirements));
    }
}
