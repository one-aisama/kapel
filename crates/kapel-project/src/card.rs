//! Project card and default environment package, created at registration (R-108).

use kapel_env::package::{Package, PackageError, Version};
use serde::{Deserialize, Serialize};

/// Whether the project is started in Kapel or already exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    New,
    Existing,
}

/// What Kapel shows about a registered project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectCard {
    pub number: u32,
    pub name: String,
    pub kind: ProjectKind,
    /// Version of the project's environment package.
    pub package: Version,
}

/// A project card together with its copy of the default package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registration {
    pub card: ProjectCard,
    pub package: Package,
}

/// Why a project cannot be registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterError {
    /// The name is empty or blank.
    EmptyName,
    ZeroNumber,
    /// A project with this name is already registered.
    DuplicateName,
    BadPackage(PackageError),
}

/// Creates the card and copies the caller's default package after validating it.
pub fn register(number: u32, name: &str, kind: ProjectKind, default: &Package) -> Result<Registration, RegisterError> {
    if name.trim().is_empty() {
        return Err(RegisterError::EmptyName);
    }
    if number == 0 {
        return Err(RegisterError::ZeroNumber);
    }
    default.validate().map_err(RegisterError::BadPackage)?;
    Ok(Registration {
        card: ProjectCard {
            number,
            name: name.to_string(),
            kind,
            package: default.version,
        },
        package: default.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::class::{Class, Element, ElementKind, Topic};

    fn package() -> Package {
        Package {
            version: Version(3),
            elements: vec![Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            }],
            docs: vec![],
        }
    }

    #[test]
    fn new_and_existing_projects_register() {
        let default = package();
        for (number, kind) in [(1, ProjectKind::New), (2, ProjectKind::Existing)] {
            let card = ProjectCard {
                number,
                name: "demo".into(),
                kind,
                package: Version(3),
            };
            let expected = Registration {
                card,
                package: default.clone(),
            };
            assert_eq!(register(number, "demo", kind, &default), Ok(expected));
        }
    }

    #[test]
    fn each_error_is_reported() {
        let default = package();
        for blank in ["", " \t"] {
            let result = register(1, blank, ProjectKind::New, &default);
            assert_eq!(result, Err(RegisterError::EmptyName));
        }
        let zero = register(0, "demo", ProjectKind::New, &default);
        assert_eq!(zero, Err(RegisterError::ZeroNumber));
        let bad = Package {
            elements: vec![],
            ..default
        };
        let result = register(1, "demo", ProjectKind::New, &bad);
        assert_eq!(result, Err(RegisterError::BadPackage(PackageError::NoElements)));
    }
}
