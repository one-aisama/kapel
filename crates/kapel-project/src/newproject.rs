//! The draft of a new project, answered step by step: from the name to the system (R-142).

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
    /// The connection or device is already in the project.
    Repeated(String),
}

/// All the answers of a finished draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProjectPlan {
    pub name: String,
    pub primary: String,
    /// All connections, the primary first.
    pub connections: Vec<String>,
    pub device: String,
    pub folder: FolderChoice,
    pub more_devices: Vec<(String, FolderChoice)>,
    pub system: String,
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
    more_connections: Option<Vec<String>>,
    more_devices: Option<Vec<(String, FolderChoice)>>,
    system: Option<String>,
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
        } else if self.more_connections.is_none() {
            Step::MoreConnections
        } else if self.more_devices.is_none() {
            Step::MoreDevices
        } else if self.system.is_none() {
            Step::System
        } else {
            Step::Ready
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
        absolute(&choice.path)?;
        self.folder = Some(choice);
        Ok(())
    }

    /// Answers with the additional connections; there may be none.
    pub fn set_more_connections(&mut self, names: &[String]) -> Result<(), DraftError> {
        self.reached(Step::MoreConnections)?;
        distinct("connection", self.primary(), names.iter())?;
        self.more_connections = Some(names.to_vec());
        Ok(())
    }

    /// Answers with the additional devices and their folders; there may be none.
    pub fn set_more_devices(&mut self, devices: &[(String, FolderChoice)]) -> Result<(), DraftError> {
        self.reached(Step::MoreDevices)?;
        let names = devices.iter().map(|(device, _)| device);
        distinct("device", self.device(), names)?;
        for (_, folder) in devices {
            absolute(&folder.path)?;
        }
        self.more_devices = Some(devices.to_vec());
        Ok(())
    }

    pub fn set_system(&mut self, name: &str) -> Result<(), DraftError> {
        self.reached(Step::System)?;
        filled("system", name)?;
        self.system = Some(name.to_string());
        Ok(())
    }

    /// The plan of the project, once every step is answered.
    pub fn finish(&self) -> Result<NewProjectPlan, DraftError> {
        let not_yet = || DraftError::NotYet(self.step());
        let primary = self.primary().ok_or_else(not_yet)?.to_string();
        let more = self.more_connections.as_ref().ok_or_else(not_yet)?;
        Ok(NewProjectPlan {
            name: self.name.clone().ok_or_else(not_yet)?,
            connections: std::iter::once(&primary).chain(more).cloned().collect(),
            primary,
            device: self.device().ok_or_else(not_yet)?.to_string(),
            folder: self.folder.clone().ok_or_else(not_yet)?,
            more_devices: self.more_devices.clone().ok_or_else(not_yet)?,
            system: self.system.clone().ok_or_else(not_yet)?,
        })
    }

    fn reached(&self, step: Step) -> Result<(), DraftError> {
        if self.step() < step {
            return Err(DraftError::NotYet(step));
        }
        Ok(())
    }

    /// Applies a change; the folder is on the device, so a new device removes it.
    /// The new primary connection and device leave the additional lists.
    fn change_device(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.device().map(str::to_string);
        change(self);
        if self.device() != before.as_deref() {
            self.folder = None;
        }
        if let (Some(primary), Some(more)) = (&self.primary, &mut self.more_connections) {
            more.retain(|name| *name != primary.name);
        }
        let device = self.device().map(str::to_string);
        if let Some(more) = &mut self.more_devices {
            more.retain(|(other, _)| Some(other) != device.as_ref());
        }
    }
}

fn absolute(path: &str) -> Result<(), DraftError> {
    filled("folder", path)?;
    if !path.starts_with('/') {
        return Err(DraftError::NotAbsolute(path.to_string()));
    }
    Ok(())
}

/// Refuses a blank name, a repeated one and the primary one.
fn distinct<'a>(
    field: &'static str,
    primary: Option<&'a str>,
    names: impl Iterator<Item = &'a String>,
) -> Result<(), DraftError> {
    let mut seen: Vec<&str> = primary.into_iter().collect();
    for name in names {
        filled(field, name)?;
        if seen.contains(&name.as_str()) {
            return Err(DraftError::Repeated(name.clone()));
        }
        seen.push(name);
    }
    Ok(())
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

    const IN_ORDER: [Answer; 7] = [
        |draft| draft.set_name("p", &[]),
        |draft| draft.set_primary("main", "a"),
        |draft| draft.accept_device(),
        |draft| draft.set_folder(folder("/work/p")),
        |draft| draft.set_more_connections(&names(&["extra", "other"])),
        |draft| draft.set_more_devices(&devices(&["b", "c"])),
        |draft| draft.set_system("s"),
    ];

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    fn devices(list: &[&str]) -> Vec<(String, FolderChoice)> {
        let pair = |name: &&str| (name.to_string(), folder("/work/p"));
        list.iter().map(pair).collect()
    }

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
            Step::MoreDevices,
            Step::System,
            Step::Ready,
        ];
        for (count, step) in steps.into_iter().enumerate() {
            let draft = answered(count);
            assert_eq!(draft.step(), step);
            let missing = (step != Step::Ready).then_some(DraftError::NotYet(step));
            assert_eq!(draft.finish().err(), missing);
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
    fn a_new_primary_or_device_leaves_the_additional_lists() {
        // The answer, then all connections and the additional devices.
        type Row = (Answer, &'static [&'static str], &'static [&'static str]);
        let table: [Row; 3] = [
            (|draft| draft.set_system("s"), &["main", "extra", "other"], &["b", "c"]),
            (|draft| draft.set_primary("other", "b"), &["other", "extra"], &["c"]),
            (|draft| draft.choose_device("c"), &["other", "extra"], &[]),
        ];
        let mut draft = answered(7);
        for (answer, connections, more) in table {
            assert_eq!(answer(&mut draft), Ok(()));
            assert_eq!(draft.set_folder(folder("/work/p")), Ok(()));
            let plan = draft.finish();
            let lists = plan.map(|plan| (plan.connections, plan.more_devices));
            assert_eq!(lists, Ok((names(connections), devices(more))));
        }
    }

    #[test]
    fn refusals_change_nothing() {
        use DraftError::{Blank, NameTaken, NotAbsolute, NotYet, Repeated};
        let table: [(usize, Answer, DraftError); 22] = [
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
            (3, |d| d.set_more_connections(&[]), NotYet(Step::MoreConnections)),
            (4, |d| d.set_more_devices(&[]), NotYet(Step::MoreDevices)),
            (5, |d| d.set_system("s"), NotYet(Step::System)),
            (6, |d| d.set_system(" "), Blank("system")),
            (4, |d| d.set_more_connections(&names(&[" "])), Blank("connection")),
            (
                4,
                |d| d.set_more_connections(&names(&["main"])),
                Repeated("main".into()),
            ),
            (4, |d| d.set_more_connections(&names(&["x", "x"])), Repeated("x".into())),
            (5, |d| d.set_more_devices(&devices(&[" "])), Blank("device")),
            (5, |d| d.set_more_devices(&devices(&["a"])), Repeated("a".into())),
            (5, |d| d.set_more_devices(&devices(&["b", "b"])), Repeated("b".into())),
            (
                5,
                |d| d.set_more_devices(&[("b".into(), folder("work"))]),
                NotAbsolute("work".into()),
            ),
        ];
        for (count, answer, error) in table {
            let mut draft = answered(count);
            assert_eq!(answer(&mut draft), Err(error));
            assert_eq!(draft, answered(count));
        }
    }
}
