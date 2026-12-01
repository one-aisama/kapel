//! The draft of a new project, answered step by step: name, primary connection, device, folder (R-142).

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

#[derive(Debug, Clone, PartialEq, Eq)]
struct Primary {
    name: String,
    device: String,
}

/// The answers given so far; a refused answer changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewProject {
    name: Option<String>,
    primary: Option<Primary>,
    chosen_device: Option<String>,
    device_answered: bool,
    folder: Option<FolderChoice>,
}

impl NewProject {
    /// The first step not yet answered.
    pub fn step(&self) -> Step {
        if self.name.is_none() {
            Step::Name
        } else if self.primary.is_none() {
            Step::PrimaryConnection
        } else if !self.device_answered {
            Step::Device
        } else if self.folder.is_none() {
            Step::Folder
        } else {
            Step::MoreConnections
        }
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The name of the primary connection.
    pub fn primary(&self) -> Option<&str> {
        self.primary.as_ref().map(|primary| primary.name.as_str())
    }

    /// The device chosen by hand, otherwise the default: the one the primary connection is on.
    pub fn device(&self) -> Option<&str> {
        let default = self.primary.as_ref().map(|primary| primary.device.as_str());
        self.chosen_device.as_deref().or(default)
    }

    pub fn folder(&self) -> Option<&FolderChoice> {
        self.folder.as_ref()
    }

    pub fn set_name(&mut self, name: &str, taken: &[String]) -> Result<(), DraftError> {
        filled("name", name)?;
        if taken.iter().any(|other| other == name) {
            return Err(DraftError::NameTaken(name.to_string()));
        }
        self.name = Some(name.to_string());
        Ok(())
    }

    /// Sets the primary connection and the device it is on, the new default.
    pub fn set_primary(&mut self, name: &str, device: &str) -> Result<(), DraftError> {
        self.reached(Step::PrimaryConnection)?;
        filled("connection", name)?;
        filled("device", device)?;
        let primary = Primary {
            name: name.to_string(),
            device: device.to_string(),
        };
        self.change_device(|draft| draft.primary = Some(primary));
        Ok(())
    }

    /// Answers the device step with a device chosen by hand.
    pub fn choose_device(&mut self, device: &str) -> Result<(), DraftError> {
        self.reached(Step::Device)?;
        filled("device", device)?;
        self.change_device(|draft| draft.chosen_device = Some(device.to_string()));
        self.device_answered = true;
        Ok(())
    }

    /// Answers the device step with the default, which then follows the primary connection.
    pub fn accept_device(&mut self) -> Result<(), DraftError> {
        self.reached(Step::Device)?;
        self.change_device(|draft| draft.chosen_device = None);
        self.device_answered = true;
        Ok(())
    }

    /// Answers the folder step with an absolute path on the device.
    pub fn set_folder(&mut self, choice: FolderChoice) -> Result<(), DraftError> {
        self.reached(Step::Folder)?;
        filled("folder", &choice.path)?;
        if !choice.path.starts_with('/') {
            return Err(DraftError::NotAbsolute(choice.path));
        }
        self.folder = Some(choice);
        Ok(())
    }

    fn reached(&self, step: Step) -> Result<(), DraftError> {
        if self.step() < step {
            return Err(DraftError::NotYet(step));
        }
        Ok(())
    }

    /// Applies a change; the folder is on the device, so a new device removes it.
    fn change_device(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.device().map(str::to_string);
        change(self);
        if self.device() != before.as_deref() {
            self.folder = None;
        }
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

    const IN_ORDER: [Answer; 4] = [
        |draft| draft.set_name("p", &[]),
        |draft| draft.set_primary("main", "a"),
        |draft| draft.accept_device(),
        |draft| draft.set_folder(folder("/work/p")),
    ];

    fn folder(path: &str) -> FolderChoice {
        FolderChoice {
            path: path.to_string(),
            create: true,
        }
    }

    fn answered(count: usize) -> NewProject {
        let mut draft = NewProject::default();
        for answer in &IN_ORDER[..count] {
            assert_eq!(answer(&mut draft), Ok(()));
        }
        draft
    }

    #[test]
    fn steps_come_in_order() {
        let steps = [
            Step::Name,
            Step::PrimaryConnection,
            Step::Device,
            Step::Folder,
            Step::MoreConnections,
        ];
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
    fn default_device_follows_the_primary_until_chosen_by_hand() {
        // The answer, then the device and the step after it.
        let table: [(Answer, &str, Step); 7] = [
            (|draft| draft.set_primary("other", "b"), "b", Step::Device),
            (|draft| draft.accept_device(), "b", Step::Folder),
            (|draft| draft.set_primary("third", "c"), "c", Step::Folder),
            (|draft| draft.choose_device("c"), "c", Step::Folder),
            (|draft| draft.set_primary("main", "a"), "c", Step::Folder),
            (|draft| draft.accept_device(), "a", Step::Folder),
            (|draft| draft.set_primary("other", "b"), "b", Step::Folder),
        ];
        let mut draft = answered(2);
        for (answer, device, step) in table {
            assert_eq!(answer(&mut draft), Ok(()));
            assert_eq!((draft.device(), draft.step()), (Some(device), step));
        }
        // A choice by hand answers the step too.
        let mut draft = answered(2);
        assert_eq!(draft.choose_device("d"), Ok(()));
        assert_eq!((draft.device(), draft.step()), (Some("d"), Step::Folder));
    }

    #[test]
    fn a_changed_device_removes_the_folder() {
        // The answer, then whether the folder is kept; each row goes on from the one before.
        let table: [(Answer, bool); 6] = [
            (|draft| draft.set_primary("other", "a"), true),
            (|draft| draft.set_primary("other", "b"), false),
            (|draft| draft.choose_device("b"), true),
            (|draft| draft.set_primary("third", "c"), true),
            (|draft| draft.accept_device(), false),
            (|draft| draft.choose_device("d"), false),
        ];
        let mut draft = answered(4);
        for (answer, kept) in table {
            assert_eq!(answer(&mut draft), Ok(()));
            let expected = kept.then(|| folder("/work/p"));
            let step = if kept { Step::MoreConnections } else { Step::Folder };
            assert_eq!((draft.folder(), draft.step()), (expected.as_ref(), step));
            assert_eq!(draft.set_folder(folder("/work/p")), Ok(()));
        }
    }

    #[test]
    fn refusals_change_nothing() {
        use DraftError::{Blank, NameTaken, NotAbsolute, NotYet};
        let table: [(usize, Answer, DraftError); 11] = [
            (
                0,
                |draft| draft.set_primary("main", "a"),
                NotYet(Step::PrimaryConnection),
            ),
            (1, |draft| draft.choose_device("a"), NotYet(Step::Device)),
            (1, |draft| draft.accept_device(), NotYet(Step::Device)),
            (2, |draft| draft.set_folder(folder("/work/p")), NotYet(Step::Folder)),
            (0, |draft| draft.set_name(" ", &[]), Blank("name")),
            (3, |draft| draft.set_folder(folder(" ")), Blank("folder")),
            (
                3,
                |draft| draft.set_folder(folder("work/p")),
                NotAbsolute("work/p".to_string()),
            ),
            (2, |draft| draft.choose_device(" "), Blank("device")),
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
