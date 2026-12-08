//! The advisory and registry lists of a remote folder's dependencies, kept in the device's project store (R-158, R-077).

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use kapel_device::sshrun;
use kapel_device::{linux_script, quote_sh};
use kapel_runs::host::Host;
use kapel_runs::listfetch::{Request, curl_fetch, fetch_lists};

use crate::remoteclone::RemoteRepo;
use crate::remotefile;
use crate::remotepull::pull_tree;

/// The list folder of the project on the device: the lists are kept there.
pub fn lists_dir(remote: &RemoteRepo) -> String {
    format!("{}/{}.lists", remote.device.root, remote.project)
}

/// The gate's own list folder, from the variables [`make_lists`] gave; `None` with no list.
pub fn gate_dir(vars: &[(String, String)]) -> Option<&str> {
    std::path::Path::new(&vars.first()?.1).parent()?.to_str()
}

/// Removes the gate's own copy of the lists once the gate is over.
pub fn drop_lists(remote: &RemoteRepo, vars: &[(String, String)]) {
    if let Some(dir) = gate_dir(vars) {
        ask(remote, &format!("rm -rf -- {}", quote_sh(dir)));
    }
}

fn ask(remote: &RemoteRepo, script: &str) -> Option<i32> {
    let limit = Duration::from_secs(120);
    let done = sshrun::run(&remote.device.target, &linux_script(script), b"", limit);
    done.ok().map(|done| done.code)
}

/// The lists of the dependencies of `folder` (outside the sandbox, no project code run): the
/// variables that name those had, `KAPEL_REGISTRY_LIST_KEPT` for a registry list kept at most
/// 7 days. A list not had leaves its variable unset, so its check has no result.
pub fn make_lists(remote: &RemoteRepo, folder: &str, cancel: &AtomicBool) -> Vec<(String, String)> {
    let host = Host::from_env();
    let fetch = curl_fetch(&host, Instant::now() + Duration::from_secs(300));
    make_with(remote, folder, cancel, &fetch)
}

fn make_with(
    remote: &RemoteRepo,
    folder: &str,
    cancel: &AtomicBool,
    fetch: &dyn Fn(Request) -> Option<String>,
) -> Vec<(String, String)> {
    let store = lists_dir(remote);
    // Each gate gets its own copy, so gates at the same time never read each other's lists.
    let (id, thread) = (std::process::id(), std::thread::current().id());
    let dir = format!("{store}/g{id}-{thread:?}");
    if ask(remote, &format!("mkdir -p {}", quote_sh(&dir))) != Some(0) {
        return Vec::new();
    }
    let work = std::env::temp_dir().join(format!("kapel-remotelists-{id}-{thread:?}"));
    // The untrusted tree is unpacked beside the output folder, where the unpack never reaches.
    let (tree, out) = (work.join("tree"), work.join("out"));
    drop(fs::remove_dir_all(&work));
    let ready = fs::create_dir_all(&out).is_ok() && fs::create_dir_all(&tree).is_ok();
    let ready = ready && pull_tree(remote, folder, &tree).is_ok();
    let lists = ready.then(|| {
        fetch_lists(&tree, &out, &|request| {
            (!cancel.load(Ordering::Relaxed)).then(|| fetch(request)).flatten()
        })
    });
    let read = |path: Option<PathBuf>| path.and_then(|path| fs::read(path).ok());
    let got = lists.map(|lists| [read(lists.advisory), read(lists.registry)]);
    drop(fs::remove_dir_all(&work));
    let names = [("advisory", "KAPEL_ADVISORY_LIST"), ("registry", "KAPEL_REGISTRY_LIST")];
    let mut vars = Vec::new();
    for (index, (kind, var)) in names.into_iter().enumerate() {
        let q = |name: String| quote_sh(&name);
        let (path, kept) = (q(format!("{dir}/{kind}.txt")), q(format!("{store}/{kind}.txt")));
        let keep_tmp = q(format!("{dir}/{kind}.kept"));
        let bytes = got.as_ref().and_then(|got| got[index].as_deref());
        // The gate's own copy is written in place; the kept copy is renewed the same way.
        let put = bytes.is_some_and(|bytes| remotefile::put(remote, &format!("{dir}/{kind}.txt"), bytes).is_ok());
        let renew = format!("cp {path} {keep_tmp} && mv -f {keep_tmp} {kept}");
        let fresh = put && ask(remote, &renew) == Some(0);
        // A failed fetch falls back to the kept list of at most 7 days (10080 minutes), no link.
        let old = format!("! test -L {kept} && test -f {kept} && test -z \"$(find {kept} -mmin +10080)\"");
        if !fresh && ask(remote, &format!("{old} && cp {kept} {path}")) != Some(0) {
            continue;
        }
        vars.push((var.to_owned(), path.trim_matches('\'').to_owned()));
        if kind == "registry" && !fresh {
            vars.push(("KAPEL_REGISTRY_LIST_KEPT".to_owned(), "1".to_owned()));
        }
    }
    if vars.is_empty() {
        ask(remote, &format!("rm -rf -- {}", quote_sh(&dir)));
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
        let vars = make_with(&remote, &folder(&dir), &AtomicBool::new(false), &reply);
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
        assert_eq!(make_with(&remote, &folder, &AtomicBool::new(false), &|_| None), []);
        fs::write(lists_dir(&remote) + "/registry.txt", "serde|1.0.0|60\n").unwrap_or_default();
        let vars = make_with(&remote, &folder, &AtomicBool::new(false), &|_| None);
        let kept = [("KAPEL_REGISTRY_LIST_KEPT".to_owned(), "1".to_owned())];
        assert_eq!(vars[1..], kept, "{vars:?}");
        fs::remove_dir_all(&dir).unwrap_or_default();
    }
}
