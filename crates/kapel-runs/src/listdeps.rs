//! Dependencies read from Cargo.lock, uv.lock, package-lock.json and requirements texts for the gate lists.

/// The package ecosystem a dependency belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Eco {
    Cargo,
    PyPi,
    Npm,
}

/// One dependency with its exact version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Dep {
    pub eco: Eco,
    pub name: String,
    pub version: String,
}

fn quoted(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
    Some(rest.trim().trim_matches('"').to_string())
}

/// Packages of a Cargo.lock text that come from a registry.
pub fn cargo_lock_deps(text: &str) -> Vec<Dep> {
    lock_deps(text, Eco::Cargo, "registry+")
}

/// Packages of a lock text whose source value starts with `registry`.
fn lock_deps(text: &str, eco: Eco, registry: &str) -> Vec<Dep> {
    let mut deps = Vec::new();
    let (mut name, mut version) = (None, None);
    for line in text.lines().map(str::trim_end).chain(["[[package]]"]) {
        if line == "[[package]]" {
            name = None;
            version = None;
        } else if let Some(value) = quoted(line, "name") {
            name = Some(value);
        } else if let Some(value) = quoted(line, "version") {
            version = Some(value);
        } else if quoted(line, "source").is_some_and(|s| s.starts_with(registry))
            && let (Some(name), Some(version)) = (name.take(), version.take())
        {
            deps.push(Dep { eco, name, version });
        }
    }
    deps
}

/// Lines `name==version` of a requirements text; the version ends at a space, `;` or `#`.
pub fn requirements_deps(text: &str) -> Vec<Dep> {
    let mut deps = Vec::new();
    for line in text.lines() {
        let Some((name, rest)) = line.trim_end_matches('\r').split_once("==") else {
            continue;
        };
        let valid = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
        if name.is_empty() || !name.chars().all(valid) {
            continue;
        }
        let end = rest.find([' ', ';', '#']).unwrap_or(rest.len());
        let (eco, name, version) = (Eco::PyPi, name.to_string(), rest[..end].to_string());
        deps.push(Dep { eco, name, version });
    }
    deps
}

/// The `node_modules` entries of a package-lock.json text that have a version and are no link.
fn npm_lock_deps(text: &str) -> Vec<Dep> {
    let lock: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let packages = lock["packages"].as_object().into_iter().flatten();
    packages
        .filter_map(|(path, entry)| {
            let (_, folder) = path.rsplit_once("node_modules/")?;
            if entry["link"] == true {
                return None;
            }
            // An alias is installed under another folder name and states its own.
            let name = entry["name"].as_str().unwrap_or(folder).to_string();
            let version = entry["version"].as_str()?.to_string();
            let eco = Eco::Npm;
            Some(Dep { eco, name, version })
        })
        .collect()
}

/// All dependencies of the (file name, text) pairs of a folder, sorted without duplicates.
pub fn all_deps(folder_files: &[(&str, &str)]) -> Vec<Dep> {
    let mut deps = Vec::new();
    for (file, text) in folder_files {
        let base = file.rsplit('/').next().unwrap_or(file);
        if base == "Cargo.lock" {
            deps.extend(cargo_lock_deps(text));
        } else if base == "package-lock.json" {
            deps.extend(npm_lock_deps(text));
        } else if base == "uv.lock" {
            deps.extend(lock_deps(text, Eco::PyPi, "{ registry = "));
        } else if base.starts_with("requirements") && base.ends_with(".txt") {
            deps.extend(requirements_deps(text));
        }
    }
    deps.sort();
    deps.dedup();
    deps
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = "version = 3\n\n[[package]]\nname = \"serde\"\nversion = \"1.0.1\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n\n[[package]]\nname = \"gitdep\"\nversion = \"0.2.0\"\nsource = \"git+https://example.org/x#abc\"\n\n[[package]]\nname = \"local\"\nversion = \"0.1.0\"\n";
    const REQ: &str = "# comment==1\nflask==2.0.1  # pinned\nrequests==2.31.0 ; python_version > \"3\"\nnumpy>=1.0\n";

    #[test]
    fn cargo_lock_keeps_registry_only() {
        let deps = cargo_lock_deps(LOCK);
        assert_eq!(deps.len(), 1);
        assert_eq!((deps[0].name.as_str(), deps[0].version.as_str()), ("serde", "1.0.1"));
    }

    #[test]
    fn requirements_skip_comments_and_ranges() {
        let deps = requirements_deps(REQ);
        let pairs: Vec<_> = deps.iter().map(|d| (d.name.as_str(), d.version.as_str())).collect();
        assert_eq!(pairs, [("flask", "2.0.1"), ("requests", "2.31.0")]);
        assert!(deps.iter().all(|d| d.eco == Eco::PyPi));
    }

    #[test]
    fn uv_lock_gives_pypi_registry_packages() {
        let uv = "[[package]]\nname = \"app\"\nversion = \"0.1.0\"\nsource = { editable = \".\" }\ndependencies = [\n    { name = \"flask\" },\n]\n\n[[package]]\nname = \"flask\"\nversion = \"3.0.0\"\nsource = { registry = \"https://pypi.org/simple\" }\n";
        let (eco, name, version) = (Eco::PyPi, "flask".to_string(), "3.0.0".to_string());
        assert_eq!(all_deps(&[("a/uv.lock", uv)]), [Dep { eco, name, version }]);
    }

    #[test]
    fn package_lock_gives_installed_packages_only() {
        let lock = r#"{"packages":{"":{"name":"app","version":"1.0.0"},
            "packages/own":{"version":"1.0.0"},
            "node_modules/own":{"resolved":"packages/own","link":true,"version":"1.0.0"},
            "node_modules/bare":{},
            "node_modules/a/node_modules/@s/b":{"version":"2.0.0"},
            "node_modules/alias":{"name":"real","version":"3.0.0"}}}"#;
        let deps = all_deps(&[("web/package-lock.json", lock)]);
        let pairs: Vec<_> = deps.iter().map(|d| (d.name.as_str(), d.version.as_str())).collect();
        assert_eq!(pairs, [("@s/b", "2.0.0"), ("real", "3.0.0")]);
        assert!(deps.iter().all(|d| d.eco == Eco::Npm));
    }

    #[test]
    fn all_deps_merges_and_dedups() {
        let files = [
            ("a/Cargo.lock", LOCK),
            ("Cargo.lock", LOCK),
            ("requirements-dev.txt", REQ),
            ("notes.txt", REQ),
        ];
        let deps = all_deps(&files);
        assert_eq!(deps.len(), 3);
        assert_eq!(deps[0].eco, Eco::Cargo);
    }
}
