//! The narrow code-reading tools of a session over one folder: code map, file skeleton, code window and combined search (R-093).

use std::fs;
use std::path::{Component, Path, PathBuf};

use kapel_code::codemap::SourceFile;
use kapel_code::{narrow, search};
use serde_json::{Value, json};

use crate::toolserver::{ToolSet, ToolSpec};

/// The extensions the remote file listing still filters by.
pub const EXTENSIONS: [&str; 12] = [
    "rs", "py", "js", "ts", "tsx", "go", "java", "c", "h", "cpp", "md", "toml",
];
const MAX_BYTES: u64 = 1024 * 1024;
/// The most source files one listing holds.
pub const MAX_FILES: usize = 5000;
const MAX_HITS: usize = 50;

/// Where the code tools read from: one file by relative path, and the listing of source files.
pub trait FileSource {
    /// The text of the file at the relative `path`.
    fn read(&self, path: &str) -> Result<String, String>;
    /// The source files and whether the listing was cut.
    fn sources(&self) -> Result<(Vec<SourceFile>, bool), String>;
}

/// The files below the folder `root` on this device.
pub struct LocalFiles {
    pub root: PathBuf,
}

/// The code-reading tools over the folder `root`; paths are relative to it.
pub struct CodeTools {
    pub root: PathBuf,
}

/// The four tools, as the list shows them.
pub(crate) fn tool_specs() -> Vec<ToolSpec> {
    let text = json!({"type": "string"});
    let number = json!({"type": "integer"});
    vec![
        spec(
            "code_map",
            "Source files and their purpose",
            json!({"query": text}),
            &[],
        ),
        spec(
            "file_skeleton",
            "Item lines of a file",
            json!({"path": text}),
            &["path"],
        ),
        spec(
            "code_window",
            "Some lines of a file",
            json!({"path": text, "start": number, "count": number}),
            &["path", "start", "count"],
        ),
        spec(
            "code_search",
            "Search paths, headers and lines",
            json!({"query": text}),
            &["query"],
        ),
    ]
}

/// The answer of the tool `name` over any file source.
pub(crate) fn call_over(files: &dyn FileSource, name: &str, arguments: &Value) -> Result<String, String> {
    let read = || files.read(text_of(arguments, "path")?);
    match name {
        "code_map" => over_sources(files, |files| search::map_rows(files, arguments["query"].as_str())),
        "file_skeleton" => Ok(narrow::skeleton(&read()?)),
        "code_window" => narrow::window(&read()?, number_of(arguments, "start")?, number_of(arguments, "count")?),
        "code_search" => {
            let query = text_of(arguments, "query")?;
            over_sources(files, |files| {
                let hits = search::search(files, query, MAX_HITS);
                hits.iter()
                    .map(|h| format!("{}:{}: {}\n", h.path, h.line, h.text))
                    .collect()
            })
        }
        _ => Err(format!("unknown tool: {name}")),
    }
}

impl ToolSet for CodeTools {
    fn list(&self) -> Vec<ToolSpec> {
        tool_specs()
    }

    fn call(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
        call_over(
            &LocalFiles {
                root: self.root.clone(),
            },
            name,
            arguments,
        )
    }
}

impl FileSource for LocalFiles {
    fn read(&self, path: &str) -> Result<String, String> {
        let inside = |c| matches!(c, Component::Normal(_) | Component::CurDir);
        if !Path::new(path).components().all(inside) {
            return Err(format!("{path}: refused, not a relative path without `..`"));
        }
        let failed = |error: std::io::Error| format!("{path}: {error}");
        let root = self.root.canonicalize().map_err(failed)?;
        let full = root.join(path).canonicalize().map_err(failed)?;
        if !full.starts_with(&root) {
            return Err(format!("{path}: refused, resolves outside the folder"));
        }
        fs::read_to_string(full).map_err(failed)
    }

    fn sources(&self) -> Result<(Vec<SourceFile>, bool), String> {
        let mut files = Vec::new();
        let cut = walk(&self.root, "", &mut files).map_err(|e| format!("cannot list the folder: {e}"))?;
        Ok((files, cut))
    }
}

/// The answer made from the source files, with a note when it is empty or the listing was cut.
fn over_sources(files: &dyn FileSource, answer: impl FnOnce(&[SourceFile]) -> String) -> Result<String, String> {
    let (files, cut) = files.sources()?;
    let mut text = answer(&files);
    if text.is_empty() {
        text.push_str("(no matches)\n");
    }
    if cut {
        text.push_str(&format!("(cut: only the first {MAX_FILES} source files were read)\n"));
    }
    Ok(text)
}

/// Adds the source files below `folder`, symlinks and entries whose type or metadata cannot
/// be read left out; true when the cap cut the walk.
fn walk(folder: &Path, prefix: &str, files: &mut Vec<SourceFile>) -> std::io::Result<bool> {
    let mut entries = fs::read_dir(folder)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!("{prefix}{name}");
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            let skipped = name.starts_with('.') || name == "target" || name == "node_modules";
            // An unreadable subfolder is left out, the rest of the walk goes on.
            if !skipped && walk(&entry.path(), &format!("{path}/"), files).unwrap_or(false) {
                return Ok(true);
            }
        } else if kind.is_file() && entry.metadata().is_ok_and(|data| data.len() <= MAX_BYTES) {
            if files.len() == MAX_FILES {
                return Ok(true);
            }
            // Bytes that are not UTF-8 text (a binary file) leave the file out.
            if let Ok(text) = fs::read_to_string(entry.path()) {
                files.push(SourceFile { path, text });
            }
        }
    }
    Ok(false)
}

fn spec(name: &str, description: &str, properties: Value, required: &[&str]) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        input_schema: json!({"type": "object", "properties": properties, "required": required}),
    }
}

fn text_of<'a>(arguments: &'a Value, key: &str) -> Result<&'a str, String> {
    arguments[key]
        .as_str()
        .ok_or_else(|| format!("`{key}` must be a string"))
}

fn number_of(arguments: &Value, key: &str) -> Result<usize, String> {
    let number = arguments[key].as_u64().and_then(|n| usize::try_from(n).ok());
    number.ok_or_else(|| format!("`{key}` must be a whole number"))
}

#[cfg(test)]
mod tests {
    use kapel_model::testdir::TestDir;
    use super::*;

    /// A fresh temp folder holding `root/` with the given files.
    fn tools(test: &str, files: &[(&str, &str)]) -> (TestDir, CodeTools) {
        let base = TestDir::new(&format!("codetools-{test}")).unwrap();
        let root = base.join("root");
        for (path, text) in files {
            let full = root.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        (base, CodeTools { root })
    }

    #[test]
    fn the_four_tools_answer() {
        let (_dir, mut set) = tools("answer", &[("src/a.rs", "//! Rate limit.\nfn limit() {}\n")]);
        let names: Vec<String> = set.list().into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["code_map", "file_skeleton", "code_window", "code_search"]);
        let map = set.call("code_map", &json!({"query": "rate"}));
        assert_eq!(map, Ok("| `src/a.rs` | Rate limit. |\n".into()));
        let skeleton = set.call("file_skeleton", &json!({"path": "src/a.rs"}));
        assert_eq!(skeleton, Ok("1: //! Rate limit.\n2: fn limit() {}\n".into()));
        let window = set.call("code_window", &json!({"path": "src/a.rs", "start": 2, "count": 1}));
        assert_eq!(window, Ok("2: fn limit() {}\n".into()));
        let found = set.call("code_search", &json!({"query": "fn limit"}));
        assert_eq!(found, Ok("src/a.rs:2: fn limit() {}\n".into()));
    }

    /// An in-memory source: the files it holds, listed uncut.
    struct Memory(Vec<(&'static str, &'static str)>);

    impl FileSource for Memory {
        fn read(&self, path: &str) -> Result<String, String> {
            let found = self.0.iter().find(|(name, _)| *name == path);
            found
                .map(|(_, text)| (*text).into())
                .ok_or_else(|| format!("{path}: missing"))
        }

        fn sources(&self) -> Result<(Vec<SourceFile>, bool), String> {
            let file = |(path, text): &(&str, &str)| SourceFile {
                path: (*path).into(),
                text: (*text).into(),
            };
            Ok((self.0.iter().map(file).collect(), false))
        }
    }

    #[test]
    fn the_tools_answer_over_an_in_memory_source() {
        let files = Memory(vec![("m.rs", "//! Rate limit.\nfn limit() {}\n")]);
        let ask = |name, arguments| call_over(&files, name, &arguments);
        assert_eq!(
            ask("code_map", json!({"query": "rate"})),
            Ok("| `m.rs` | Rate limit. |\n".into())
        );
        let skeleton = ask("file_skeleton", json!({"path": "m.rs"}));
        assert_eq!(skeleton, Ok("1: //! Rate limit.\n2: fn limit() {}\n".into()));
        let window = ask("code_window", json!({"path": "m.rs", "start": 2, "count": 1}));
        assert_eq!(window, Ok("2: fn limit() {}\n".into()));
        assert_eq!(
            ask("code_search", json!({"query": "fn limit"})),
            Ok("m.rs:2: fn limit() {}\n".into())
        );
        assert!(ask("file_skeleton", json!({"path": "x.rs"})).is_err());
    }

    #[test]
    fn paths_leaving_the_folder_are_refused() {
        let (_dir, mut set) = tools("refused", &[("a.rs", ""), ("../out.rs", "secret\n")]);
        let outside = set.root.join("../out.rs");
        #[cfg_attr(not(unix), allow(unused_mut, reason = "only unix adds the symbolic link"))]
        let mut paths = vec!["../out.rs", outside.to_str().unwrap()];
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, set.root.join("link.rs")).unwrap();
            paths.push("link.rs");
        }
        for path in paths {
            let arguments = json!({"path": path, "start": 1, "count": 1});
            for name in ["file_skeleton", "code_window"] {
                let answer = set.call(name, &arguments);
                assert!(answer.is_err_and(|e| e.contains("refused")), "{name} {path}");
            }
        }
        let map = set.call("code_map", &json!({}));
        assert_eq!(map, Ok("| `a.rs` | (no header) |\n".into()));
    }

    #[test]
    fn the_walk_takes_only_small_source_files_outside_skipped_folders() {
        let big = "x".repeat(1024 * 1024 + 1);
        let files = [".git/a.rs", "target/b.rs", "node_modules/c.js", "e/f.md"];
        let (_dir, mut set) = tools("walk", &files.map(|path| (path, "")));
        fs::write(set.root.join("big.rs"), big).unwrap();
        let map = set.call("code_map", &json!({}));
        assert_eq!(map, Ok("| `e/f.md` | (no header) |\n".into()));
    }

    #[test]
    fn every_utf8_text_file_is_listed_and_a_binary_one_is_not() {
        let files = [
            ("package.json", "{}"),
            ("run.sh", "echo needle\n"),
            ("Makefile", "all:\n"),
        ];
        let (_dir, mut set) = tools("text", &files);
        fs::write(set.root.join("d.bin"), [0xff, 0xfe, 0x00]).unwrap();
        let map = set.call("code_map", &json!({}));
        let rows = "| `Makefile` | (no header) |\n| `package.json` | (no header) |\n| `run.sh` | (no header) |\n";
        assert_eq!(map, Ok(rows.into()));
        let found = set.call("code_search", &json!({"query": "needle"}));
        assert_eq!(found, Ok("run.sh:1: echo needle\n".into()));
    }

    #[test]
    fn a_map_or_search_without_matches_says_so() {
        let (_dir, mut set) = tools("nothing", &[("a.rs", "//! Rate limit.\n")]);
        for name in ["code_map", "code_search"] {
            let answer = set.call(name, &json!({"query": "absent"}));
            assert_eq!(answer, Ok("(no matches)\n".into()), "{name}");
        }
    }

    /// A folder that can be listed but not entered (names and types are read, metadata is not);
    /// its permissions come back on drop, so also when the test fails.
    #[cfg(unix)]
    struct Unenterable(PathBuf, fs::Permissions);

    #[cfg(unix)]
    impl Unenterable {
        fn new(folder: PathBuf) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let before = fs::metadata(&folder).unwrap().permissions();
            fs::set_permissions(&folder, fs::Permissions::from_mode(0o600)).unwrap();
            Self(folder, before)
        }
    }

    #[cfg(unix)]
    impl Drop for Unenterable {
        fn drop(&mut self) {
            // A panic here, during a failing test, would abort the whole test run.
            let _ = fs::set_permissions(&self.0, self.1.clone());
        }
    }

    #[cfg(unix)]
    #[test]
    fn entries_with_unreadable_metadata_do_not_end_the_walk() {
        let (_dir, mut set) = tools("broken", &[("a/b.rs", ""), ("c.rs", "")]);
        let both = "| `a/b.rs` | (no header) |\n| `c.rs` | (no header) |\n";
        for (folder, left) in [("a", "| `c.rs` | (no header) |\n"), ("", "(no matches)\n")] {
            let _locked = Unenterable::new(set.root.join(folder));
            // A privileged user enters the folder all the same, so nothing is broken for it.
            let privileged = fs::metadata(set.root.join("a/b.rs")).is_ok();
            let map = set.call("code_map", &json!({}));
            assert_eq!(map, Ok(if privileged { both } else { left }.into()), "{folder:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_test_gets_the_folder_permissions_back() {
        let (_dir, set) = tools("restored", &[("a.rs", "")]);
        let permissions = || fs::metadata(&set.root).unwrap().permissions();
        let before = permissions();
        let failed = std::panic::catch_unwind(|| {
            let _locked = Unenterable::new(set.root.clone());
            // Unwinds like a failed assertion, without printing a panic message.
            std::panic::resume_unwind(Box::new(()));
        });
        assert!(failed.is_err());
        assert_eq!(permissions(), before);
    }

    #[test]
    fn a_cut_walk_says_so() {
        let (_dir, mut set) = tools("cap", &[]);
        fs::create_dir_all(&set.root).unwrap();
        for number in 0..=MAX_FILES {
            fs::write(set.root.join(format!("{number}.rs")), "").unwrap();
        }
        let map = set.call("code_map", &json!({})).unwrap();
        assert_eq!(map.lines().count(), MAX_FILES + 1);
        assert!(map.ends_with("(cut: only the first 5000 source files were read)\n"));
    }
}
