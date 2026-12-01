//! The checked tree on disk, with its code map rebuilt by kapel-code (R-076).

use std::fs;
use std::io;
use std::path::Path;

use kapel_code::codemap::build_map;
use kapel_code::mapfs::collect_sources;
use kapel_merge::mapqueue::FreshTree;

/// The committed map text and the rebuild result of one real directory, both taken at read time.
pub struct CheckedTree {
    committed: String,
    rebuilt: Result<String, Vec<String>>,
}

impl CheckedTree {
    /// Reads the tree the caller prepared in `root`; `map_file` is relative to it. Each CRLF of
    /// the committed map is read as LF, and an absent map is the empty text. Writes nothing.
    pub fn read(root: &Path, map_file: &Path) -> io::Result<CheckedTree> {
        let committed = match fs::read_to_string(root.join(map_file)) {
            Ok(text) => text.replace("\r\n", "\n"),
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let rebuilt = build_map(&collect_sources(root)?);
        Ok(CheckedTree { committed, rebuilt })
    }
}

impl FreshTree for CheckedTree {
    fn committed_map(&self) -> String {
        self.committed.clone()
    }

    fn rebuild_map(&self) -> Result<String, Vec<String>> {
        self.rebuilt.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_merge::mapqueue::{MapStep, prepare_map};

    const MODULE: &str = "crates/demo/src/lib.rs";
    const MAP: &str = "docs/map.md";

    /// A temp tree with one module of the given text.
    fn tree(name: &str, module: &str) -> io::Result<TestDir> {
        let root = TestDir::new("freshtree", name)?;
        fs::create_dir_all(root.join("crates/demo/src"))?;
        fs::create_dir_all(root.join("docs"))?;
        fs::write(root.join(MODULE), module)?;
        Ok(root)
    }

    fn built(root: &Path) -> io::Result<String> {
        build_map(&collect_sources(root)?).map_err(|missing| io::Error::other(missing.join(", ")))
    }

    fn read(root: &Path) -> io::Result<CheckedTree> {
        CheckedTree::read(root, Path::new(MAP))
    }

    #[test]
    fn built_map_is_kept_with_lf_and_with_crlf() -> io::Result<()> {
        let root = tree("keep", "//! Demo.\n")?;
        let map = built(&root)?;
        for text in [map.clone(), map.replace('\n', "\r\n")] {
            fs::write(root.join(MAP), &text)?;
            assert_eq!(prepare_map(&read(&root)?), Ok(MapStep::Keep));
            assert_eq!(fs::read_to_string(root.join(MAP))?, text);
        }
        Ok(())
    }

    #[test]
    fn changed_header_without_a_rebuilt_map_gives_the_new_text_to_write() -> io::Result<()> {
        let root = tree("changed", "//! Demo.\n")?;
        let old = built(&root)?;
        fs::write(root.join(MAP), &old)?;
        fs::write(root.join(MODULE), "//! Changed.\n")?;
        let new = built(&root)?;
        assert!(new.contains("| `crates/demo/src/lib.rs` | Changed. |"));
        assert_eq!(prepare_map(&read(&root)?), Ok(MapStep::Write(new)));
        assert_eq!(fs::read_to_string(root.join(MAP))?, old);
        Ok(())
    }

    #[test]
    fn source_without_a_header_is_named_by_the_rebuild_error() -> io::Result<()> {
        let root = tree("noheader", "fn demo() {}\n")?;
        assert_eq!(read(&root)?.rebuild_map(), Err(vec![MODULE.to_string()]));
        Ok(())
    }

    #[test]
    fn absent_map_reads_as_empty_text_and_is_not_created() -> io::Result<()> {
        let root = tree("nomap", "//! Demo.\n")?;
        assert_eq!(read(&root)?.committed_map(), "");
        assert!(!root.join(MAP).exists());
        Ok(())
    }
}
