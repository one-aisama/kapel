//! The draft of a new project, answered step by step: name and primary connection (R-142).

/// The steps of a new project, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Name,
    PrimaryConnection,
    Device,
    Folder,
    MoreConnections,
    MoreDevices,
    System,
    Ready,
}

/// The folder of the project on its device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderChoice {
    pub path: String,
    /// Make the folder if it is missing.
    pub create: bool,
}

/// Why an answer is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DraftError {
    /// The answered step is later than the current one.
    NotYet(Step),
    /// The named field is blank.
    Blank(&'static str),
    NameTaken(String),
    NotAbsolute(String),
}

/// The answers given so far; a refused answer changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewProject {
    name: Option<String>,
    primary: Option<String>,
    device: Option<String>,
}

impl NewProject {
    /// The first step not yet answered.
    pub fn step(&self) -> Step {
        if self.name.is_none() {
            Step::Name
        } else if self.primary.is_none() {
            Step::PrimaryConnection
        } else {
            Step::Device
        }
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The name of the primary connection.
    pub fn primary(&self) -> Option<&str> {
        self.primary.as_deref()
    }

    /// The device of the project: by default the one the primary connection is on.
    pub fn device(&self) -> Option<&str> {
        self.device.as_deref()
    }

    pub fn set_name(&mut self, name: &str, taken: &[String]) -> Result<(), DraftError> {
        filled("name", name)?;
        if taken.iter().any(|other| other == name) {
            return Err(DraftError::NameTaken(name.to_string()));
        }
        self.name = Some(name.to_string());
        Ok(())
    }

    /// Sets the primary connection; the device becomes the one it is on.
    pub fn set_primary(&mut self, name: &str, device: &str) -> Result<(), DraftError> {
        self.reached(Step::PrimaryConnection)?;
        filled("connection", name)?;
        filled("device", device)?;
        self.primary = Some(name.to_string());
        self.device = Some(device.to_string());
        Ok(())
    }

    fn reached(&self, step: Step) -> Result<(), DraftError> {
        if self.step() < step {
            return Err(DraftError::NotYet(step));
        }
        Ok(())
    }
}

fn filled(field: &'static str, text: &str) -> Result<(), DraftError> {
    if text.trim().is_empty() {
        return Err(DraftError::Blank(field));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Answer = fn(&mut NewProject) -> Result<(), DraftError>;

    const IN_ORDER: [Answer; 2] = [|draft| draft.set_name("p", &[]), |draft| draft.set_primary("main", "a")];

    fn answered(count: usize) -> NewProject {
        let mut draft = NewProject::default();
        for answer in &IN_ORDER[..count] {
            assert_eq!(answer(&mut draft), Ok(()));
        }
        draft
    }

    #[test]
    fn first_steps_come_in_order() {
        let steps = [Step::Name, Step::PrimaryConnection, Step::Device];
        for (count, step) in steps.into_iter().enumerate() {
            assert_eq!(answered(count).step(), step);
        }
        let mut draft = answered(2);
        assert_eq!((draft.primary(), draft.device()), (Some("main"), Some("a")));
        // Earlier steps may be answered again.
        assert_eq!(draft.set_name("q", &[]), Ok(()));
        assert_eq!(draft.set_primary("other", "b"), Ok(()));
        assert_eq!((draft.step(), draft.name()), (Step::Device, Some("q")));
        assert_eq!((draft.primary(), draft.device()), (Some("other"), Some("b")));
    }

    #[test]
    fn refusals_change_nothing() {
        use DraftError::{Blank, NameTaken, NotYet};
        let table: [(usize, Answer, DraftError); 5] = [
            (
                0,
                |draft| draft.set_primary("main", "a"),
                NotYet(Step::PrimaryConnection),
            ),
            (0, |draft| draft.set_name(" ", &[]), Blank("name")),
            (2, |draft| draft.set_primary(" ", "b"), Blank("connection")),
            (2, |draft| draft.set_primary("other", ""), Blank("device")),
            (
                2,
                |draft| draft.set_name("q", &["q".to_string()]),
                NameTaken("q".to_string()),
            ),
        ];
        for (count, answer, error) in table {
            let mut draft = answered(count);
            assert_eq!(answer(&mut draft), Err(error));
            assert_eq!(draft, answered(count));
        }
    }
}
