//! Hot spots a unit touches that no safety-net test covers yet (R-111).

/// The title prefix of a safety-net test unit; the rest of the title is the spot it covers.
pub const SAFETY_NET: &str = "Safety net:";

/// The hot spots (paths, or folder prefixes ending in '/') that `unit_files` touch and `covered` lacks.
pub fn spots_without_net(unit_files: &[String], spots: &[String], covered: &[String]) -> Vec<String> {
    let within = |path: &str, folder: &str| folder.ends_with('/') && path.starts_with(folder);
    spots
        .iter()
        .filter(|spot| !covered.contains(spot))
        .filter(|spot| {
            unit_files
                .iter()
                .any(|file| file == *spot || within(file, spot) || within(spot, file))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_the_touched_and_uncovered_spots_are_named() {
        let spots = list(&["a.rs", "src/", "b.rs"]);
        let cases: [(&[&str], &[&str], &[&str]); 6] = [
            (&["a.rs"], &[], &["a.rs"]),
            (&["a.rs"], &["a.rs"], &[]),
            (&["src/x.rs", "b.rs"], &["b.rs"], &["src/"]),
            (&["src/"], &[], &["src/"]),
            (&["a.rs.bak", "src.rs", "c.rs"], &[], &[]),
            (&[], &[], &[]),
        ];
        for (files, covered, expected) in cases {
            let found = spots_without_net(&list(files), &spots, &list(covered));
            assert_eq!(found, list(expected), "{files:?}");
        }
        let held = spots_without_net(&list(&["lib/"]), &list(&["lib/c.rs", "d.rs"]), &[]);
        assert_eq!(held, list(&["lib/c.rs"]));
    }
}
