//! The page and window types of the interface (R-120, R-129).

pub mod device_new;
pub mod folders;
pub mod newproject;

/// Where the folder browser puts the chosen folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FolderTarget {
    Main,
    Extra(String),
}

/// A page of the interface; projects, works, devices and systems are named by string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Sessions,
    Switch,
    Notices,
    Quit,
    Projects,
    Project(String),
    Work { project: String, work: String },
    SystemPicker(String),
    NewProject,
    PickLinks,
    PickDevices,
    Folders(FolderTarget),
    Processes,
    Connect,
    Device(String),
    DeviceNew,
    Harness(String),
    HarnessNew,
    Systems,
    System(String),
    Settings,
}

/// One window of the stack.
#[derive(Clone, Debug)]
pub struct Win {
    pub page: Page,
    pub sel: usize,
    pub tab: usize,
    pub peek: bool,
    pub query: String,
    pub searching: bool,
    pub filter: usize,
}
