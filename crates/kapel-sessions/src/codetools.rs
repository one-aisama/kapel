//! The narrow code-reading tools of a session over one folder: file skeleton and code window (R-093).

use std::fs;
use std::path::{Component, Path, PathBuf};

use kapel_code::narrow;
use serde_json::{Value, json};

use crate::toolserver::{ToolSet, ToolSpec};

/// The code-reading tools over the folder `root`; paths are relative to it.
pub struct CodeTools {
    pub root: PathBuf,
}

impl ToolSet for CodeTools {
    fn list(&self) -> Vec<ToolSpec> {
        let text = json!({"type": "string"});
        let number = json!({"type": "integer"});
        vec![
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
        ]
    }

    fn call(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
        match name {
            "file_skeleton" => Ok(narrow::skeleton(&self.read(arguments)?)),
            "code_window" => narrow::window(
                &self.read(arguments)?,
                number_of(arguments, "start")?,
                number_of(arguments, "count")?,
            ),
            _ => Err(format!("unknown tool: {name}")),
        }
    }
}

impl CodeTools {
    /// The text of the file named by the argument `path`, if it lies inside the root.
    fn read(&self, arguments: &Value) -> Result<String, String> {
        let path = text_of(arguments, "path")?;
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
    use super::*;

    /// A fresh temp folder holding `root/` with the given files.
    fn tools(test: &str, files: &[(&str, &str)]) -> CodeTools {
        let base = std::env::temp_dir().join(format!("kapel-codetools-{}-{test}", std::process::id()));
        let root = base.join("root");
        let _ = fs::remove_dir_all(&base);
        for (path, text) in files {
            let full = root.join(path);
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(full, text).unwrap();
        }
        CodeTools { root }
    }

    #[test]
    fn the_two_tools_answer() {
        let mut set = tools("answer", &[("src/a.rs", "//! Rate limit.\nfn limit() {}\n")]);
        let names: Vec<String> = set.list().into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["file_skeleton", "code_window"]);
        let skeleton = set.call("file_skeleton", &json!({"path": "src/a.rs"}));
        assert_eq!(skeleton, Ok("1: //! Rate limit.\n2: fn limit() {}\n".into()));
        let window = set.call("code_window", &json!({"path": "src/a.rs", "start": 2, "count": 1}));
        assert_eq!(window, Ok("2: fn limit() {}\n".into()));
    }

    #[test]
    fn paths_leaving_the_folder_are_refused() {
        let mut set = tools("refused", &[("a.rs", ""), ("../out.rs", "secret\n")]);
        let outside = set.root.join("../out.rs");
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
    }
}
