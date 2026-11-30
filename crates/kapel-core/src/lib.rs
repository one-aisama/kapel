//! Kapel core: the client protocol and, later, the core loop that serves it.
pub mod channel;
pub mod codec;
pub mod core;
pub mod failures;
pub mod handler;
pub mod protocol;
#[cfg(unix)]
pub mod server;
