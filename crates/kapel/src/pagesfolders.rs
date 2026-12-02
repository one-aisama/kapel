//! The folder browser of this device as the pages ask for it: list and create folders (R-142).

use kapel_core::pages::Refusal;
use kapel_link::Folders;
use kapel_project::folders::{FolderError, create_folder, list_folders};
use std::path::Path;

/// The variable that names the home folder of the user.
const HOME: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

fn refused(error: FolderError) -> Refusal {
    Refusal::Refused(error.to_string())
}

/// The subfolders of `path`; an empty path means the home folder of the user.
pub fn list(path: &str) -> Result<Folders, Refusal> {
    let path = if path.is_empty() {
        std::env::var(HOME).map_err(|_| Refusal::Refused("the home folder of the user is not known".to_string()))?
    } else {
        path.to_string()
    };
    let entries = list_folders(Path::new(&path)).map_err(refused)?;
    Ok(Folders { path, entries })
}

/// Creates the folder named by the full path `path`; its parent must exist.
pub fn create(path: &str) -> Result<(), Refusal> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err(refused(FolderError::NotAbsolute));
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name().and_then(|name| name.to_str())) else {
        return Err(refused(FolderError::BadName));
    };
    create_folder(parent, name).map(drop).map_err(refused)
}
