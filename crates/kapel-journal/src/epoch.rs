//! Process-wide journal epoch: a kept fold is valid only inside the epoch it was made in.

use std::sync::atomic::{AtomicU64, Ordering};

static EPOCH: AtomicU64 = AtomicU64::new(0);

/// The current epoch.
pub fn epoch() -> u64 {
    EPOCH.load(Ordering::SeqCst)
}

/// Starts a new epoch; called when a journal owner is opened, rolled back or dropped.
pub fn bump() {
    EPOCH.fetch_add(1, Ordering::SeqCst);
}
