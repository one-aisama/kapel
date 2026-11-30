//! Stale code map verdict: compares the committed map with its rebuild and names the modules (R-076).

use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapVerdict {
    Fresh,
    /// `modules` is sorted; it is empty when only text outside the rows differs.
    Stale {
        modules: Vec<String>,
    },
    MissingHeader(Vec<String>),
}

/// `rebuilt` is the result of the rebuild: the map text, or the modules without a header.
pub fn verdict(committed: &str, rebuilt: Result<&str, &[String]>) -> MapVerdict {
    let rebuilt = match rebuilt {
        Ok(text) => text,
        Err(missing) => return MapVerdict::MissingHeader(missing.to_vec()),
    };
    if committed == rebuilt {
        return MapVerdict::Fresh;
    }
    let old = rows(committed);
    let new = rows(rebuilt);
    let paths: BTreeSet<&str> = old.keys().chain(new.keys()).copied().collect();
    let modules = paths
        .into_iter()
        .filter(|path| old.get(path) != new.get(path))
        .map(str::to_string)
        .collect();
    MapVerdict::Stale { modules }
}

/// Purposes by module path; a repeated row stays visible as a second purpose.
fn rows(map: &str) -> BTreeMap<&str, Vec<&str>> {
    let mut rows: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let parsed = map
        .lines()
        .filter_map(|line| line.strip_prefix("| `")?.strip_suffix(" |")?.split_once("` | "));
    for (path, purpose) in parsed {
        rows.entry(path).or_default().push(purpose);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAP: &str = "# Code map\n\n| File | Purpose |\n|---|---|\n\
                       | `a.rs` | First. |\n| `b.rs` | Second. |\n";

    fn stale(modules: &[&str]) -> MapVerdict {
        MapVerdict::Stale {
            modules: modules.iter().map(|m| m.to_string()).collect(),
        }
    }

    #[test]
    fn changed_header_without_rebuild_is_stale_and_names_the_module() {
        let rebuilt = MAP.replace("Second.", "Changed.");
        assert_eq!(verdict(MAP, Ok(&rebuilt)), stale(&["b.rs"]));
    }

    #[test]
    fn added_and_removed_modules_are_named() {
        let rebuilt = MAP.replace("| `a.rs` | First. |", "| `c.rs` | Third. |");
        assert_eq!(verdict(MAP, Ok(&rebuilt)), stale(&["a.rs", "c.rs"]));
    }

    #[test]
    fn manual_edit_outside_rows_is_stale_without_modules() {
        let committed = MAP.replace("# Code map", "# My code map");
        assert_eq!(verdict(&committed, Ok(MAP)), stale(&[]));
    }

    #[test]
    fn missing_header_is_reported_with_the_modules() {
        let missing = ["d.rs".to_string()];
        let expected = MapVerdict::MissingHeader(missing.to_vec());
        assert_eq!(verdict(MAP, Err(&missing)), expected);
    }

    #[test]
    fn equal_texts_are_fresh() {
        assert_eq!(verdict(MAP, Ok(MAP)), MapVerdict::Fresh);
    }
}
