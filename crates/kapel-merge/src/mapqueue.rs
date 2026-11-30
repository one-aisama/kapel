//! The queue rebuilds the code map on the fresh main branch and refuses a stale one (R-076).

use crate::mapcheck::{MapVerdict, verdict};
use crate::queue::{AdmitError, Admitted, Check, Queue};

/// The tree of the checked stack applied on the fresh main branch.
pub trait FreshTree {
    /// The code map text committed in this tree.
    fn committed_map(&self) -> String;
    /// The map rebuilt from the sources of this tree, or the modules without a header.
    fn rebuild_map(&self) -> Result<String, Vec<String>>;
}

/// What the queue does with the map of a tree before the joint check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapStep {
    Keep,
    /// The rebuilt text that must be written into the tree.
    Write(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MapAdmitError {
    /// The map of the checked tree is not fresh.
    Map(MapVerdict),
    Queue(AdmitError),
}

/// Always rebuilds the map; a missing header is an error that lists the modules.
pub fn prepare_map(tree: &impl FreshTree) -> Result<MapStep, Vec<String>> {
    let rebuilt = tree.rebuild_map()?;
    if rebuilt == tree.committed_map() {
        Ok(MapStep::Keep)
    } else {
        Ok(MapStep::Write(rebuilt))
    }
}

/// [`Queue::admit`] behind a rebuild of the map on the checked tree; a map that is not fresh
/// leaves the queue unchanged.
pub fn admit_fresh_map(
    queue: &mut Queue,
    check: &Check,
    green: bool,
    tree: &impl FreshTree,
) -> Result<Admitted, MapAdmitError> {
    let rebuilt = tree.rebuild_map();
    let rebuilt = rebuilt.as_ref().map(String::as_str).map_err(Vec::as_slice);
    match verdict(&tree.committed_map(), rebuilt) {
        MapVerdict::Fresh => queue.admit(check, green).map_err(MapAdmitError::Queue),
        refused => Err(MapAdmitError::Map(refused)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::Entry;

    const OLD: &str = "| `a.rs` | First. |\n";
    const NEW: &str = "| `a.rs` | Changed. |\n";

    struct Tree {
        committed: String,
        rebuilt: Result<String, Vec<String>>,
    }

    impl FreshTree for Tree {
        fn committed_map(&self) -> String {
            self.committed.clone()
        }

        fn rebuild_map(&self) -> Result<String, Vec<String>> {
            self.rebuilt.clone()
        }
    }

    fn stale_tree() -> Tree {
        Tree {
            committed: OLD.into(),
            rebuilt: Ok(NEW.into()),
        }
    }

    fn queue_and_check(base: &str) -> (Queue, Check) {
        let mut queue = Queue::new("m0");
        let entry = Entry {
            unit: "U-1".into(),
            change: "c1".into(),
        };
        assert_eq!(queue.push(entry), Ok(()));
        let check = Check {
            base: base.into(),
            stack: vec!["c1".into()],
        };
        (queue, check)
    }

    #[test]
    fn stale_map_does_not_merge_and_the_error_names_the_module() {
        let (mut queue, check) = queue_and_check("m0");
        let before = queue.clone();
        let stale = MapVerdict::Stale {
            modules: vec!["a.rs".into()],
        };
        let refused = admit_fresh_map(&mut queue, &check, true, &stale_tree());
        assert_eq!(refused, Err(MapAdmitError::Map(stale)));
        assert_eq!(queue, before);
    }

    #[test]
    fn same_stack_merges_after_the_prepared_text_is_written() {
        let (mut queue, check) = queue_and_check("m0");
        let mut tree = stale_tree();
        assert_eq!(prepare_map(&tree), Ok(MapStep::Write(NEW.into())));
        tree.committed = NEW.into();
        assert_eq!(prepare_map(&tree), Ok(MapStep::Keep));
        let merged = admit_fresh_map(&mut queue, &check, true, &tree).map(|a| a.merged.len());
        assert_eq!(merged, Ok(1));
        assert_eq!(queue.head, "c1");
    }

    #[test]
    fn missing_header_refuses() {
        let (mut queue, check) = queue_and_check("m0");
        let before = queue.clone();
        let missing = vec!["d.rs".to_string()];
        let tree = Tree {
            committed: OLD.into(),
            rebuilt: Err(missing.clone()),
        };
        assert_eq!(prepare_map(&tree), Err(missing.clone()));
        let refused = admit_fresh_map(&mut queue, &check, true, &tree);
        let expected = MapAdmitError::Map(MapVerdict::MissingHeader(missing));
        assert_eq!(refused, Err(expected));
        assert_eq!(queue, before);
    }

    #[test]
    fn stale_base_is_still_the_queue_error() {
        let (mut queue, check) = queue_and_check("other");
        let tree = Tree {
            committed: NEW.into(),
            rebuilt: Ok(NEW.into()),
        };
        let refused = admit_fresh_map(&mut queue, &check, true, &tree);
        assert_eq!(refused, Err(MapAdmitError::Queue(AdmitError::StaleBase)));
    }
}
