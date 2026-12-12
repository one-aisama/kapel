//! Missing check tool: exit code and reading of the report file.

use std::path::Path;

/// Exit code of a check that could not run because a tool is missing; not the limiter busy code.
pub const TOOL_MISSING_EXIT: i32 = 69;
/// Environment variable naming the report file a check writes.
pub const REPORT_VAR: &str = "KAPEL_TOOL_REPORT";

const LINE_PREFIX: &str = "missing-tool:";
const MAX_NAME: usize = 64;
const MAX_NAMES: usize = 16;

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Names of missing tools from a report file: sorted, unique, at most 16.
pub fn read_report(path: &Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut names: Vec<String> = text
        .lines()
        .filter_map(|line| line.strip_prefix(LINE_PREFIX))
        .map(str::trim)
        .filter(|name| valid_name(name))
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    names.truncate(MAX_NAMES);
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_model::testdir::TestDir;

    fn report(tag: &str, text: &str) -> (TestDir, std::path::PathBuf) {
        let dir = TestDir::new(&format!("toolmiss-{tag}")).unwrap();
        let path = dir.join("report");
        std::fs::write(&path, text).unwrap_or_default();
        (dir, path)
    }

    #[test]
    fn constants() {
        assert_eq!(TOOL_MISSING_EXIT, 69);
        assert_eq!(REPORT_VAR, "KAPEL_TOOL_REPORT");
    }

    #[test]
    fn differs_from_limiter_busy_code() {
        assert_ne!(TOOL_MISSING_EXIT, crate::local::Limiter::default().busy_code);
    }

    #[test]
    fn sorted_unique_and_filtered() {
        let long = "a".repeat(65);
        let text = format!(
            "missing-tool: zeta\nmissing-tool: alpha.1\nmissing-tool: zeta\nnoise\nmissing-tool: bad name\nmissing-tool: a/b\nmissing-tool: {long}\nmissing-tool:\n"
        );
        let (_dir, path) = report("filter", &text);
        assert_eq!(read_report(&path), vec!["alpha.1", "zeta"]);
        std::fs::remove_file(path).unwrap_or_default();
    }

    #[test]
    fn at_most_sixteen_names() {
        let text: String = (0..20).map(|i| format!("missing-tool: t{i:02}\n")).collect();
        let (_dir, path) = report("many", &text);
        let names = read_report(&path);
        assert_eq!(names.len(), 16);
        assert_eq!(names[0], "t00");
        std::fs::remove_file(path).unwrap_or_default();
    }

    #[test]
    fn missing_file_gives_empty_list() {
        assert!(read_report(Path::new("/nonexistent/kapel-report")).is_empty());
    }
}
