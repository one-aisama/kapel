//! Wiring: connects the module libraries to the journal and to each other (R-099, R-100).

pub mod active;
mod base;
pub mod buildloop;
#[cfg(test)]
mod buildloop_faults;
pub mod codegate;
pub mod counter;
pub mod device;
pub mod devicewithdraw;
pub mod diffcheck;
pub mod envlife;
pub mod failure;
pub mod freshtree;
mod gated;
pub mod gatepath;
pub mod gateresult;
pub mod giveout;
mod handin;
pub mod inbox;
pub mod linecount;
pub mod linestart;
pub mod merge;
pub mod mergeadmit;
pub mod mergeapply;
pub mod mergerun;
#[cfg(test)]
pub mod mergetestmap;
pub mod pick;
pub mod plan;
pub mod projectlife;
pub mod reconcile;
pub mod release;
pub mod reviewfacts;
pub mod rolemodel;
pub mod rulescheck;
pub mod run;
pub mod runevents;
pub mod session;
pub mod sessionexec;
pub mod settingslog;
pub mod skeletongate;
pub mod status;
pub mod subcenter;
mod subcenterstart;
pub mod systemgate;
pub mod systemword;
#[cfg(test)]
mod testdir;
pub mod unitclone;
pub mod unitdiff;
pub mod usageguard;
pub mod violation;
pub mod waker;
pub mod wave;
pub mod withdraw;
pub mod word;
pub mod workway;
