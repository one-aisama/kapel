//! The narrow code-reading tools of a session over any file source (R-093).

use serde_json::Value;

use crate::codetools::{FileSource, call_over, tool_specs};
use crate::toolserver::{ToolSet, ToolSpec};

/// The four code-reading tools over the file source it holds.
pub struct SourceTools(pub Box<dyn FileSource + Send>);

impl ToolSet for SourceTools {
    fn list(&self) -> Vec<ToolSpec> {
        tool_specs()
    }

    fn call(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
        call_over(self.0.as_ref(), name, arguments)
    }
}

#[cfg(test)]
mod tests {
    use kapel_code::codemap::SourceFile;
    use serde_json::json;

    use super::*;

    /// One file in memory; a path with `..` is refused.
    struct Memory;

    impl FileSource for Memory {
        fn read(&self, path: &str) -> Result<String, String> {
            match path {
                "m.rs" => Ok("//! Rate limit.\nfn limit() {}\n".into()),
                _ if path.contains("..") => Err(format!("{path}: refused")),
                _ => Err(format!("{path}: missing")),
            }
        }

        fn sources(&self) -> Result<(Vec<SourceFile>, bool), String> {
            Ok((Vec::new(), false))
        }
    }

    fn tools() -> SourceTools {
        SourceTools(Box::new(Memory))
    }

    #[test]
    fn the_four_tools_are_listed() {
        let names: Vec<String> = tools().list().into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["code_map", "file_skeleton", "code_window", "code_search"]);
    }

    #[test]
    fn a_window_is_answered_and_a_parent_path_refused() {
        let mut set = tools();
        let window = set.call("code_window", &json!({"path": "m.rs", "start": 2, "count": 1}));
        assert_eq!(window, Ok("2: fn limit() {}\n".into()));
        let parent = set.call("code_window", &json!({"path": "../m.rs", "start": 1, "count": 1}));
        assert!(parent.is_err_and(|e| e.contains("refused")));
    }

    #[test]
    fn an_unknown_tool_is_an_error() {
        assert!(tools().call("nothing", &json!({})).is_err());
    }
}
