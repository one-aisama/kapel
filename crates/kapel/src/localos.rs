//! The operating system of this device (R-007, R-061).

use kapel_device::card::Os;

/// The system this program was built for; any other than Windows and macOS counts as Linux.
pub(crate) fn local_os() -> Os {
    if cfg!(target_os = "windows") {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Macos
    } else {
        Os::Linux
    }
}
