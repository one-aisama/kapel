//! Puts the gate derived from the project's skeleton.toml into a loaded project (R-110).

use std::path::Path;

use kapel_project::localproject::LocalProject;
use kapel_project::skeletongate::{derive_gate, merge_owner};

/// The project with `gate` replaced by the steps derived from .kapel/template/skeleton.toml plus the owner's
/// steps; without that file the project stays as written.
pub fn with_skeleton_gate(mut file: LocalProject, repo: &Path) -> Result<LocalProject, String> {
    let path = repo.join(".kapel/template/skeleton.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(file),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let derived = derive_gate(&text).map_err(|error| format!("{}: {error:?}", path.display()))?;
    file.gate = merge_owner(derived, std::mem::take(&mut file.gate));
    Ok(file)
}
