//! The documents and repository of the served project as the pages show them (R-107, R-127).

use std::path::Path;

use kapel_link::Document;
use kapel_project::localproject::parse_project;

/// The plan, requirements and code map files named in the local project file of `folder`, paths as written
/// there; none when that file cannot be read.
pub(crate) fn documents(folder: &Path) -> Vec<Document> {
    let text = std::fs::read_to_string(folder.join(".kapel/project.toml"));
    let Some(file) = text.ok().and_then(|text| parse_project(&text).ok()) else {
        return Vec::new();
    };
    let named = [
        ("plan", Some(file.plan)),
        ("requirements", Some(file.requirements)),
        ("code map", file.code_map),
    ];
    let documents = named.into_iter().filter_map(|(name, path)| {
        Some(Document {
            name: name.to_string(),
            path: path?,
        })
    });
    documents.collect()
}

/// The canonical path of the served repository folder; none when the folder is gone.
pub(crate) fn repository(folder: &Path) -> Option<String> {
    let absolute = folder.canonicalize().ok()?;
    Some(absolute.display().to_string())
}

#[cfg(all(test, unix))]
mod tests {
    use crate::host::Host;
    use crate::pageslive::HostLive;
    use crate::serve::tests::sample;
    use kapel_link::Document;
    use kapel_pages::live::Live;
    use std::sync::Arc;

    #[test]
    fn only_the_served_project_has_documents_and_a_repository() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, repo) = sample("pagesdocs")?;
        let host = Arc::new(Host::new()?);
        let mut live = HostLive::new(host).with_project("demo".into(), repo.clone());
        let document = |name: &str, path: &str| Document {
            name: name.into(),
            path: path.into(),
        };
        let mut expected = vec![
            document("plan", "plan.toml"),
            document("requirements", "requirements.md"),
        ];
        assert_eq!(live.documents("demo"), expected);
        let file = repo.join(".kapel/project.toml");
        let text = std::fs::read_to_string(&file)?;
        std::fs::write(&file, format!("{text}code_map = \"docs/map.md\"\n"))?;
        expected.push(document("code map", "docs/map.md"));
        assert_eq!(live.documents("demo"), expected);
        let canonical = repo.canonicalize()?.display().to_string();
        assert_eq!(live.repository("demo"), Some(canonical));
        assert_eq!(live.documents("other"), []);
        assert_eq!(live.repository("other"), None);
        Ok(())
    }
}
