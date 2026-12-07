//! Composes the advisory and registry list files of a folder's dependencies from fetched pages.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::Instant;

use crate::host::Host;
use crate::listcollect::collect;
use crate::listdeps::{Dep, all_deps};
use crate::listosv::{advisory_lines, osv_ids, osv_query_body, osv_severity};
use crate::listreg::{published_secs, registry_line, registry_url};
use crate::prepare::{finish, isolated};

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

/// The arguments of curl for one request; `None` for an address that is not https. The body of
/// a post is read from stdin: a large one does not fit on a command line.
fn curl_args(request: &Request) -> Option<Vec<&str>> {
    // `-q` has to be first: no curl config file of the home is read. `--globoff`: a package
    // name from a lock file must never expand into many requests.
    let flags = "-q --globoff --silent --location --proto =https --proto-redir =https \
                 --max-redirs 3 --max-time 60 --max-filesize 33554432 --write-out";
    let mut args: Vec<&str> = flags.split_whitespace().collect();
    // The code follows the body: a 404 is an answer ("absent"), not a failed fetch.
    args.push("\n%{http_code}");
    let url = match request {
        Request::Get(url) => url,
        Request::Post(url, _) => {
            args.extend(["--header", "Content-Type: application/json", "--data-binary", "@-"]);
            url
        }
    };
    url.starts_with("https://").then(|| {
        args.push(url);
        args
    })
}

/// The real fetcher: curl outside the sandbox with a cleared environment, until `deadline`.
pub fn curl_fetch(host: &Host, deadline: Instant) -> impl Fn(Request) -> Option<String> + '_ {
    move |request| {
        let mut command = isolated("curl", host, deadline, None)?;
        command.args(curl_args(&request)?).stdout(Stdio::piped());
        if let Request::Post(_, body) = &request {
            let (reader, mut writer) = std::io::pipe().ok()?;
            command.stdin(reader);
            let body = body.clone();
            // Written aside: curl reads only once it runs. A broken pipe shows as its failure.
            thread::spawn(move || drop(writer.write_all(body.as_bytes())));
        }
        let output = finish(&mut command, deadline)?;
        let text = String::from_utf8(output.stdout)
            .ok()
            .filter(|_| output.status.success())?;
        let (body, code) = text.rsplit_once('\n')?;
        matches!(code, "200" | "404").then(|| body.to_string())
    }
}

fn advisory_text(deps: &[Dep], fetch: &dyn Fn(Request) -> Option<String>) -> Option<String> {
    let url = "https://api.osv.dev/v1/querybatch";
    let mut ids = Vec::new();
    // The service takes at most 1000 queries in one batch.
    for chunk in deps.chunks(1000) {
        let reply = fetch(Request::Post(url.to_string(), osv_query_body(chunk)))?;
        ids.extend(osv_ids(&reply, chunk.len())?);
    }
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

/// The dependencies that the dependency files of `folder` name.
fn deps_of(folder: &Path) -> Vec<Dep> {
    let files = collect(folder);
    // `all_deps` looks at the file name only, so no path separator of the system matters.
    let pairs: Vec<(&str, &str)> = files
        .iter()
        .filter_map(|(path, text)| Some((path.file_name()?.to_str()?, text.as_str())))
        .collect();
    all_deps(&pairs)
}

/// Whether `folder` has a dependency that the lists would tell of.
pub(crate) fn has_deps(folder: &Path) -> bool {
    !deps_of(folder).is_empty()
}

/// Writes a new file at `path`. A link planted there is removed, never followed.
pub(crate) fn put(path: PathBuf, bytes: &[u8]) -> Option<PathBuf> {
    drop(fs::remove_file(&path));
    let mut file = OpenOptions::new().write(true).create_new(true).open(&path).ok()?;
    file.write_all(bytes).ok().map(|()| path)
}

/// Reads the dependency files of `folder`, gets the pages through `fetch` and writes the two
/// list files into `dest`.
pub fn fetch_lists(folder: &Path, dest: &Path, fetch: &dyn Fn(Request) -> Option<String>) -> Lists {
    let deps = deps_of(folder);
    if deps.is_empty() {
        return Lists {
            advisory: None,
            registry: None,
        };
    }
    let write = |name: &str, text: Option<String>| put(dest.join(name), text?.as_bytes());
    Lists {
        advisory: write("advisory.txt", advisory_text(&deps, fetch)),
        registry: write("registry.txt", registry_text(&deps, fetch)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listdeps::Eco;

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
    fn curl_takes_only_https_and_never_expands_an_address() {
        let url = "https://example.org/{a,b}".to_string();
        let post = Request::Post(url.clone(), "{}".to_string());
        for request in [Request::Get(url.clone()), post] {
            let args = curl_args(&request).unwrap_or_default();
            assert_eq!(args.first(), Some(&"-q"));
            assert!(args.contains(&"--globoff"));
            for flag in ["--proto", "--proto-redir"] {
                assert!(args.windows(2).any(|pair| pair == [flag, "=https"]));
            }
            assert_eq!(args.last(), Some(&url.as_str()));
        }
        for other in ["http://example.org", "file:///etc/hosts", "-Kfile"] {
            assert_eq!(curl_args(&Request::Get(other.to_string())), None);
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
    fn an_npm_package_is_asked_of_the_advisories_and_its_registry() {
        let lock = r#"{"packages":{"node_modules/left-pad":{"version":"1.3.0"}}}"#;
        let dir = folder("npm", &[("package-lock.json", lock)]);
        let lists = fetch_lists(&dir, &dir, &|request| match request {
            Request::Get(url) if url == "https://registry.npmjs.org/left-pad" => {
                Some(r#"{"versions":{"1.3.0":{}},"time":{"1.3.0":"1970-01-01T00:01:00Z"}}"#.to_string())
            }
            other => fake(other),
        });
        let read = |path: Option<PathBuf>| path.and_then(|path| fs::read_to_string(path).ok());
        assert_eq!(read(lists.advisory).as_deref(), Some("left-pad|1.3.0|low|RUSTSEC-1\n"));
        assert_eq!(read(lists.registry).as_deref(), Some("left-pad|1.3.0|60\n"));
    }

    #[test]
    fn more_than_a_batch_of_dependencies_is_asked_in_parts() {
        let dep = Dep {
            eco: Eco::Npm,
            name: "a".to_string(),
            version: "1".to_string(),
        };
        let sizes = std::cell::RefCell::new(Vec::new());
        let text = advisory_text(&vec![dep; 1001], &|request| {
            let Request::Post(_, body) = request else {
                return None;
            };
            let size = body.matches("ecosystem").count();
            sizes.borrow_mut().push(size);
            Some(format!(r#"{{"results":[{}]}}"#, vec!["{}"; size].join(",")))
        });
        assert_eq!((text.as_deref(), sizes.into_inner()), (Some(""), vec![1000, 1]));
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
