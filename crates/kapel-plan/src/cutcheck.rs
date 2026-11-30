//! Cut check: refuses a cut when a part is estimated above the cut target.
use crate::Settings;
use std::fmt;

/// Why a cut was refused: the first part above the target (or no parts at all).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutRefusal {
    pub part_index: usize,
    pub size: u32,
    pub target: u32,
}

impl fmt::Display for CutRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.size == 0 {
            write!(f, "the cut has no parts")
        } else {
            write!(
                f,
                "part {} is estimated at {} lines, above the cut target of {} lines",
                self.part_index, self.size, self.target
            )
        }
    }
}

/// Accepts a cut only when it has parts and every part is within the cut target.
pub fn check_cut(part_sizes: &[u32], settings: &Settings) -> Result<(), CutRefusal> {
    let target = settings.cut_target_lines;
    if part_sizes.is_empty() {
        return Err(CutRefusal {
            part_index: 0,
            size: 0,
            target,
        });
    }
    match part_sizes.iter().position(|&size| size > target) {
        Some(part_index) => Err(CutRefusal {
            part_index,
            size: part_sizes[part_index],
            target,
        }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_at_the_target_pass() {
        assert_eq!(check_cut(&[100, 50, 100], &Settings::default()), Ok(()));
    }

    #[test]
    fn part_above_target_names_its_index() {
        let refusal = check_cut(&[10, 101, 200], &Settings::default()).unwrap_err();
        assert_eq!(
            refusal,
            CutRefusal {
                part_index: 1,
                size: 101,
                target: 100
            }
        );
        assert!(refusal.to_string().contains("part 1"));
    }

    #[test]
    fn empty_list_is_refused() {
        let refusal = check_cut(&[], &Settings::default()).unwrap_err();
        assert_eq!((refusal.part_index, refusal.size), (0, 0));
        assert!(refusal.to_string().contains("no parts"));
    }

    #[test]
    fn custom_target_is_used() {
        let settings = Settings {
            cut_target_lines: 40,
            ..Settings::default()
        };
        assert_eq!(check_cut(&[40], &settings), Ok(()));
        assert_eq!(check_cut(&[41], &settings).unwrap_err().target, 40);
    }
}
