//! The mapping of the environment section of the link to the project card (R-107, R-084).

use kapel_link::EnvironmentSection;

use crate::data::card::{Document, Environment};

fn document(document: kapel_link::Document) -> Document {
    Document {
        name: document.name,
        path: document.path,
    }
}

/// The card shows the version, rules and documents; the name of the system is part of its information.
pub(super) fn environment(section: EnvironmentSection) -> Environment {
    Environment {
        package_version: section.package_version,
        package_unreadable: section.systems_unreadable,
        rules: section.rules,
        documents: section.documents.into_iter().map(document).collect(),
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError, Page};

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    #[test]
    fn the_environment_page_gives_the_version_rules_and_documents() {
        let page = Page::ProjectEnvironment(EnvironmentSection {
            system: Some("s".to_owned()),
            package_version: Some("1".to_owned()),
            systems_unreadable: Some("broken".to_owned()),
            rules: vec!["english".to_owned()],
            documents: vec![kapel_link::Document {
                name: "guide".to_owned(),
                path: "docs/guide.md".to_owned(),
            }],
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.environment("p");
        let expected = Environment {
            package_version: Some("1".to_owned()),
            package_unreadable: Some("broken".to_owned()),
            rules: vec!["english".to_owned()],
            documents: vec![Document {
                name: "guide".to_owned(),
                path: "docs/guide.md".to_owned(),
            }],
        };
        assert_eq!(shown, Some(expected));
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert_eq!(failed.environment("p"), None);
    }
}
