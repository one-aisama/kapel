//! Sample data: stand-in content for every area.

pub mod card;
pub mod cardinfo;
pub mod devices;
pub mod harness;
pub mod newproject;
pub mod norms;
pub mod notices;
pub mod processes;
pub mod projects;
pub mod sessions;
pub mod settings;
pub mod systems;
pub mod work;

/// The sample source, with the state of every area.
#[derive(Default)]
pub struct Sample {
    pub sessions: sessions::State,
    pub work: work::State,
    pub notices: notices::State,
    pub projects: projects::State,
    pub card: card::State,
    pub newproject: newproject::State,
    pub processes: processes::State,
    pub devices: devices::State,
    pub harness: harness::State,
    pub systems: systems::State,
    pub norms: norms::State,
    pub settings: settings::State,
}
