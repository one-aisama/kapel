//! Composes the advisory and registry list files of a folder's dependencies from fetched pages.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::listcollect::collect;
use crate::listdeps::{Dep, all_deps};
use crate::listosv::{advisory_lines, osv_ids, osv_query_body, osv_severity};
use crate::listreg::{published_secs, registry_line, registry_url};

/// One request of the list fetch: a page, or a body sent to an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Get(String),
    Post(String, String),
}

/// The files written by `fetch_lists`; a list is `None` when it could not be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lists {
    pub advisory: Option<PathBuf>,
    pub registry: Option<PathBuf>,
}

fn advisory_text(deps: &[Dep], fetch: &dyn Fn(Request) -> Option<String>) -> Option<String> {
    let url = "https://api.osv.dev/v1/querybatch".to_string();
    let reply = fetch(Request::Post(url, osv_query_body(deps)))?;
    let ids = osv_ids(&reply, deps.len())?;
    let mut severities = Vec::new();
    for found in &ids {
        let mut levels = Vec::new();
        for id in found {
            let page = fetch(Request::Get(format!("https://api.osv.dev/v1/vulns/{id}")))?;
            levels.push(osv_severity(&page));
        }
        severities.push(levels);
    }
    Some(advisory_lines(deps, &ids, &severities))
}

fn registry_text(deps: &[Dep], fetch: &dyn Fn(Request) -> Option<String>) -> Option<String> {
    let mut text = String::new();
    for dep in deps {
        let page = fetch(Request::Get(registry_url(dep)))?;
        // A version missing from its page is left out: the age check then finds it missing.
        text.extend(published_secs(dep, &page).map(|secs| registry_line(dep, secs) + "\n"));
    }
    Some(text)
}

/// Reads the dependency files of `folder`, gets the pages through `fetch` and writes the two
/// list files into `dest`.
pub fn fetch_lists(folder: &Path, dest: &Path, fetch: &dyn Fn(Request) -> Option<String>) -> Lists {
    let files = collect(folder);
    // `all_deps` looks at the file name only, so no path separator of the system matters.
    let pairs: Vec<(&str, &str)> = files
        .iter()
        .filter_map(|(path, text)| Some((path.file_name()?.to_str()?, text.as_str())))
        .collect();
    let deps = all_deps(&pairs);
    if deps.is_empty() {
        return Lists {
            advisory: None,
            registry: None,
        };
    }
    let write = |name: &str, text: Option<String>| {
        let path = dest.join(name);
        let text = text?;
        // A link planted at the path is removed, never followed.
        drop(fs::remove_file(&path));
        let mut file = OpenOptions::new().write(true).create_new(true).open(&path).ok()?;
        file.write_all(text.as_bytes()).ok().map(|()| path)
    };
    Lists {
        advisory: write("advisory.txt", advisory_text(&deps, fetch)),
        registry: write("registry.txt", registry_text(&deps, fetch)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";

    fn folder(test: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kapel-listfetch-{test}-{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap_or_default();
        for (name, text) in files {
            fs::create_dir_all(dir.join(name).parent().unwrap_or(&dir)).unwrap_or_default();
            fs::write(dir.join(name), text).unwrap_or_default();
        }
        dir
    }

    fn fake(request: Request) -> Option<String> {
        let page = |text: &str| Some(text.to_string());
        match request {
            Request::Post(..) => page(r#"{"results":[{"vulns":[{"id":"RUSTSEC-1"}]}]}"#),
            Request::Get(url) if url.contains("vulns") => page(r#"{"database_specific":{"severity":"LOW"}}"#),
            Request::Get(_) => page(r#"{"versions":[{"num":"1.0.0","created_at":"1970-01-01T00:01:00Z"}]}"#),
        }
    }

    #[test]
    fn both_lists_are_written() {
        let dir = folder("both", &[("Cargo.lock", LOCK), ("victim", "keep")]);
        // A link planted at a list path is replaced, not followed.
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("victim"), dir.join("advisory.txt")).unwrap_or_default();
        let lists = fetch_lists(&dir, &dir, &fake);
        let read = |path: Option<PathBuf>| fs::read_to_string(path.unwrap_or_default()).unwrap_or_default();
        assert_eq!(read(lists.advisory), "serde|1.0.0|low|RUSTSEC-1\n");
        assert_eq!(read(lists.registry), "serde|1.0.0|60\n");
        assert_eq!(fs::read_to_string(dir.join("victim")).unwrap_or_default(), "keep");
    }

    #[test]
    fn failed_fetch_or_no_dependency_gives_none() {
        let dir = folder("failed", &[("Cargo.lock", LOCK)]);
        let failing = |request: Request| fake(request).filter(|page| !page.contains("RUSTSEC"));
        let lists = fetch_lists(&dir, &dir, &failing);
        assert!(lists.advisory.is_none() && lists.registry.is_some());
        let empty = folder("empty", &[("notes.txt", LOCK)]);
        let lists = fetch_lists(&empty, &empty, &fake);
        assert_eq!((lists.advisory, lists.registry), (None, None));
    }

    #[test]
    fn nested_files_are_read_and_a_missing_version_leaves_one_line_out() {
        let dir = folder(
            "nested",
            &[("Cargo.lock", LOCK), ("docs/requirements.txt", "flask==2.0.1\n")],
        );
        let lists = fetch_lists(&dir, &dir, &|request| match request {
            Request::Get(url) if url.contains("flask") => Some("{}".to_string()),
            other => fake(other),
        });
        let read = fs::read_to_string(lists.registry.unwrap_or_default()).unwrap_or_default();
        assert_eq!(read, "serde|1.0.0|60\n");
    }
}
