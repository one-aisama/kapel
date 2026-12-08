//! The advisory and registry lists of a remote folder's dependencies, kept in the device's project store (R-158, R-077).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use kapel_device::sshrun;
use kapel_device::{linux_script, quote_sh};
use kapel_runs::host::Host;
use kapel_runs::listfetch::{Request, curl_fetch, fetch_lists};

use crate::remoteclone::RemoteRepo;
use crate::remotefile;
use crate::remotepull::pull_tree;

/// How long one command on the device and the whole fetch may take.
const ASK_SECS: u64 = 120;
const FETCH_SECS: u64 = 300;

/// The list folder of the project on the device: the lists are kept there.
pub fn lists_dir(remote: &RemoteRepo) -> String {
    format!("{}/{}.lists", remote.device.root, remote.project)
}

fn ask(remote: &RemoteRepo, script: &str) -> Option<i32> {
    let limit = Duration::from_secs(ASK_SECS);
    let done = sshrun::run(&remote.device.target, &linux_script(script), b"", limit);
    done.ok().map(|done| done.code)
}

/// The lists of the dependencies of `folder` (outside the sandbox, no project code run): the
/// variables that name those had, `KAPEL_REGISTRY_LIST_KEPT` for a registry list kept at most
/// 7 days. A list not had leaves its variable unset, so its check has no result.
pub fn make_lists(remote: &RemoteRepo, folder: &str) -> Vec<(String, String)> {
    let host = Host::from_env();
    let fetch = curl_fetch(&host, Instant::now() + Duration::from_secs(FETCH_SECS));
    make_with(remote, folder, &fetch)
}

fn make_with(remote: &RemoteRepo, folder: &str, fetch: &dyn Fn(Request) -> Option<String>) -> Vec<(String, String)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = lists_dir(remote);
    if ask(remote, &format!("mkdir -p {}", quote_sh(&dir))) != Some(0) {
        return Vec::new();
    }
    let work = std::env::temp_dir().join(format!(
        "kapel-remotelists-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let (tree, out): (PathBuf, PathBuf) = (work.join("tree"), work.join("out"));
    let ready = fs::create_dir_all(&tree)
        .and_then(|()| fs::create_dir_all(&out))
        .is_ok();
    let lists = (ready && pull_tree(remote, folder, &tree).is_ok()).then(|| fetch_lists(&tree, &out, fetch));
    let read = |path: Option<PathBuf>| path.and_then(|path| fs::read(path).ok());
    let got = lists.map(|lists| [read(lists.advisory), read(lists.registry)]);
    drop(fs::remove_dir_all(&work));
    let names = [("advisory", "KAPEL_ADVISORY_LIST"), ("registry", "KAPEL_REGISTRY_LIST")];
    let mut vars = Vec::new();
    for (index, (kind, var)) in names.into_iter().enumerate() {
        let path = format!("{dir}/{kind}.txt");
        let bytes = got.as_ref().and_then(|got| got[index].as_deref());
        let fresh = bytes.is_some_and(|bytes| remotefile::put(remote, &path, bytes).is_ok());
        let quoted = quote_sh(&path);
        // A failed fetch falls back to the kept list of at most 7 days (10080 minutes), no link.
        let kept = format!("! test -L {quoted} && test -f {quoted} && test -z \"$(find {quoted} -mmin +10080)\"");
        if !fresh && ask(remote, &kept) != Some(0) {
            ask(remote, &format!("rm -f -- {quoted}"));
            continue;
        }
        vars.push((var.to_owned(), path));
        if kind == "registry" && !fresh {
            vars.push(("KAPEL_REGISTRY_LIST_KEPT".to_owned(), "1".to_owned()));
        }
    }
    vars
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::remoterun::tests::{remote, temp};

    const LOCK: &str = "[[package]]\nname = \"serde\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n";

    /// A remote whose stand-in ssh runs each command here; its root is `dir`.
    fn device(dir: &std::path::Path) -> RemoteRepo {
        let mut remote = remote(dir, "/home/u", "eval \"$last\"");
        remote.device.root = dir.display().to_string();
        remote
    }

    fn folder(dir: &std::path::Path) -> String {
        let tree = dir.join("unit");
        fs::create_dir_all(&tree).unwrap_or_default();
        fs::write(tree.join("Cargo.lock"), LOCK).unwrap_or_default();
        tree.display().to_string()
    }

    fn reply(request: Request) -> Option<String> {
        match request {
            Request::Post(..) => Some(r#"{"results":[{"vulns":[]}]}"#.to_owned()),
            Request::Get(url) if url.contains("crates.io") => {
                Some(r#"{"version":{"created_at":"2020-01-01T00:00:00Z"}}"#.to_owned())
            }
            Request::Get(_) => None,
        }
    }

    #[test]
    fn the_lists_are_made_on_the_device_and_named() {
        let dir = temp("lists-made");
        let remote = device(&dir);
        let vars = make_with(&remote, &folder(&dir), &reply);
        let names: Vec<&str> = vars.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["KAPEL_ADVISORY_LIST", "KAPEL_REGISTRY_LIST"], "{vars:?}");
        for (_, path) in &vars {
            assert!(
                path.starts_with(&lists_dir(&remote)) && fs::metadata(path).is_ok(),
                "{path}"
            );
        }
        fs::remove_dir_all(&dir).unwrap_or_default();
    }

    #[test]
    fn a_failed_fetch_uses_a_kept_list_and_none_leaves_the_variables_unset() {
        let dir = temp("lists-kept");
        let (remote, folder) = (device(&dir), folder(&dir));
        assert_eq!(make_with(&remote, &folder, &|_| None), []);
        fs::write(lists_dir(&remote) + "/registry.txt", "serde|1.0.0|60\n").unwrap_or_default();
        let vars = make_with(&remote, &folder, &|_| None);
        let kept = [("KAPEL_REGISTRY_LIST_KEPT".to_owned(), "1".to_owned())];
        assert_eq!(vars.len(), 2, "{vars:?}");
        assert_eq!(vars[1..], kept);
        assert!(vars[0].0 == "KAPEL_REGISTRY_LIST");
        fs::remove_dir_all(&dir).unwrap_or_default();
    }
}
