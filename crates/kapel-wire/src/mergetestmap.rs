//! Test fake of a checked tree whose code map is fresh, shared by the merge tests (R-076).

use kapel_merge::mapqueue::FreshTree;

/// The committed map equals the rebuilt one.
pub struct FreshMapTree;

const MAP: &str = "| `a.rs` | First. |\n";

impl FreshTree for FreshMapTree {
    fn committed_map(&self) -> String {
        MAP.into()
    }

    fn rebuild_map(&self) -> Result<String, Vec<String>> {
        Ok(MAP.into())
    }
}
