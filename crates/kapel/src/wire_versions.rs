//! A merged green commit gets its version number in the journal (R-080).

use kapel_core::core::Core;
use kapel_wire::versions::publish_version;

/// Publishes the version of the merged `commit`; a failure is printed, as the merge already
/// happened (a journal fault stays set in the core).
pub fn published(core: &mut Core, project: &str, commit: &str) {
    if let Err(error) = publish_version(core, project, commit) {
        eprintln!("kapel: version of {commit} not published: {error}");
    }
}
