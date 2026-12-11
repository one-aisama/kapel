//! Kapel core: the client protocol and, later, the core loop that serves it.
pub mod channel;
pub mod channel_acl;
pub mod client;
pub mod codec;
pub mod core;
pub mod cpuuse;
pub mod failures;
pub mod handler;
pub mod pages;
pub mod peer;
#[cfg(target_os = "macos")]
#[allow(unsafe_code, reason = "macOS peer lookup, R-021")]
pub mod peer_macos;
#[cfg(windows)]
#[allow(unsafe_code, reason = "Win32 peer lookup, R-021")]
pub mod peer_windows;
pub mod protocol;
pub mod server;
pub mod turnmark;
