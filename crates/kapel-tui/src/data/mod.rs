//! What the pages read and send, one trait per area (R-125).

pub mod card;
pub mod devices;
pub mod harness;
pub mod journal;
pub mod newproject;
pub mod norms;
pub mod notices;
pub mod processes;
pub mod projects;
pub mod sessions;
pub mod settings;
pub mod systems;
pub mod work;

/// Why an action was not done.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Refusal {
    NotFound,
    Already,
    /// The names of what still uses the item.
    UsedBy(Vec<String>),
    Invalid,
    /// The reason the core gave, in its own words.
    Said(String),
    Unavailable,
    /// The session is finished and takes no message.
    Finished,
}
