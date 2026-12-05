//! Kapel core: the client protocol and, later, the core loop that serves it.
pub mod channel;
pub mod channel_acl;
pub mod client;
pub mod codec;
pub mod core;
pub mod failures;
pub mod handler;
pub mod pages;
pub mod peer;
#[cfg(windows)]
pub mod peer_windows;
pub mod protocol;
pub mod server;
