//! Sub-center scopes: items and path areas of two sub-centers never overlap (R-016).

use std::path::Path;

use thiserror::Error;

/// What one sub-center owns: work items and path-prefix areas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub owner: String,
    pub items: Vec<String>,
    pub areas: Vec<String>,
}

/// Why a new scope is refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Overlap {
    #[error("scope of {owner} is empty")]
    Empty { owner: String },
    #[error("item {item} already belongs to {other}")]
    Item { other: String, item: String },
    #[error("area {area} overlaps area {other_area} of {other}")]
    Area {
        other: String,
        area: String,
        other_area: String,
    },
}

/// One area is a prefix of the other, compared on whole path segments.
fn areas_overlap(a: &str, b: &str) -> bool {
    let (a, b) = (Path::new(a), Path::new(b));
    a.starts_with(b) || b.starts_with(a)
}

/// Checks that `new` is not empty and shares no item or area with any existing scope.
pub fn check_new_scope(existing: &[Scope], new: &Scope) -> Result<(), Overlap> {
    if new.items.is_empty() && new.areas.is_empty() {
        return Err(Overlap::Empty {
            owner: new.owner.clone(),
        });
    }
    for other in existing {
        if let Some(item) = new.items.iter().find(|i| other.items.contains(i)) {
            return Err(Overlap::Item {
                other: other.owner.clone(),
                item: item.clone(),
            });
        }
        for area in &new.areas {
            if let Some(other_area) = other.areas.iter().find(|o| areas_overlap(area, o)) {
                return Err(Overlap::Area {
                    other: other.owner.clone(),
                    area: area.clone(),
                    other_area: other_area.clone(),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(owner: &str, items: &[&str], areas: &[&str]) -> Scope {
        Scope {
            owner: owner.into(),
            items: items.iter().map(|s| s.to_string()).collect(),
            areas: areas.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn different_items_pass() {
        let existing = [scope("a", &["U-1"], &[])];
        assert_eq!(check_new_scope(&existing, &scope("b", &["U-2"], &[])), Ok(()));
    }

    #[test]
    fn same_item_refused() {
        let existing = [scope("a", &["U-1"], &[])];
        let err = check_new_scope(&existing, &scope("b", &["U-1"], &[])).unwrap_err();
        assert_eq!(
            err,
            Overlap::Item {
                other: "a".into(),
                item: "U-1".into()
            }
        );
    }

    #[test]
    fn nested_area_refused() {
        let existing = [scope("a", &[], &["crates/a"])];
        let err = check_new_scope(&existing, &scope("b", &[], &["crates/a/src"])).unwrap_err();
        assert!(matches!(err, Overlap::Area { ref other, .. } if other == "a"));
        assert!(check_new_scope(&[scope("a", &[], &["crates/a/src"])], &scope("b", &[], &["crates/a"])).is_err());
    }

    #[test]
    fn sibling_prefix_area_passes() {
        let existing = [scope("a", &[], &["crates/a"])];
        assert_eq!(check_new_scope(&existing, &scope("b", &[], &["crates/ab"])), Ok(()));
    }

    #[test]
    fn empty_scope_refused() {
        let err = check_new_scope(&[], &scope("b", &[], &[])).unwrap_err();
        assert_eq!(err, Overlap::Empty { owner: "b".into() });
    }
}
