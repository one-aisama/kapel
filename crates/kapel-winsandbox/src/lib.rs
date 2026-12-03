//! Crate kapel-winsandbox: the one place of the workspace that calls Win32; a stub on other systems (R-077, R-133).

#[cfg(windows)]
pub mod attrs;
pub mod cmdline;
#[cfg(windows)]
pub mod desktop;
#[cfg(windows)]
pub mod job;
#[cfg(windows)]
pub mod logon;
#[cfg(windows)]
pub mod secret;
#[cfg(windows)]
pub mod sid;
#[cfg(windows)]
pub mod spawn;
#[cfg(windows)]
pub mod token;

/// Whether this system has the Windows sandbox; `false` means 'no sandbox'.
pub fn supported() -> bool {
    cfg!(windows)
}
