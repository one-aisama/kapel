//! The reviewer's write ban lives in the tool set of its session, not in its prompt (R-057).

/// Tools that write to the working tree.
pub const WRITE_TOOLS: [&str; 3] = ["Edit", "Write", "NotebookEdit"];

/// The write tools found in a tool list.
pub fn banned_in(tools: &[String]) -> Vec<String> {
    tools
        .iter()
        .filter(|t| WRITE_TOOLS.contains(&t.as_str()))
        .cloned()
        .collect()
}

/// Err naming the write tools when the list holds any.
pub fn check_reviewer_tools(tools: &[String]) -> Result<(), Vec<String>> {
    let found = banned_in(tools);
    if found.is_empty() { Ok(()) } else { Err(found) }
}

/// The tool list without the write tools, order kept.
pub fn allowed_tools(all: &[String]) -> Vec<String> {
    all.iter()
        .filter(|t| !WRITE_TOOLS.contains(&t.as_str()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn list_with_write_is_refused_naming_it() {
        let r = check_reviewer_tools(&v(&["Read", "Write", "Grep"]));
        assert_eq!(r, Err(v(&["Write"])));
    }

    #[test]
    fn read_only_list_passes() {
        assert_eq!(check_reviewer_tools(&v(&["Read", "Grep", "Bash"])), Ok(()));
    }

    #[test]
    fn allowed_tools_drops_write_tools_and_keeps_order() {
        let all = v(&["Read", "Edit", "Grep", "Write", "NotebookEdit", "Bash"]);
        let out = allowed_tools(&all);
        assert_eq!(out, v(&["Read", "Grep", "Bash"]));
        assert!(banned_in(&out).is_empty());
    }

    #[test]
    fn empty_tool_list_passes_the_ban_lives_in_the_list() {
        assert_eq!(check_reviewer_tools(&[]), Ok(()));
    }
}
