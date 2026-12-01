//! Library of the `kapel` program: what the binary drives.

mod claudeargs;
pub mod detach;
pub mod devcheck;
pub mod drive;
pub mod feed;
pub mod gatejob;
pub mod harness;
pub mod host;
pub mod localconfig;
mod localos;
pub mod mergejob;
pub mod ownerstops;
pub mod projectfiles;
pub mod queued;
pub mod recover;
pub mod remotelaunch;
pub mod remotesandbox;
mod reviewjournal;
pub mod reviews;
pub mod serve;
pub mod sessiontask;
pub mod stop;
pub mod turns;
pub mod unitdirs;
pub mod usage;
pub mod wire_register;
pub mod wire_secrets;
