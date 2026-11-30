//! One review for a batch of small units of one module, one verdict each (R-057).

/// A unit offered for a batch review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchUnit {
    pub id: String,
    pub module: String,
    pub lines: u32,
    pub tests_only: bool,
    pub from_finding: bool,
}

/// Why a batch is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchRefusal {
    Empty,
    OtherModule { unit: String },
    TooLarge { unit: String, lines: u32 },
    NotSmallKind { unit: String },
}

/// Checks that the units may be reviewed together; `small_lines` is the
/// setting small_review_lines.
pub fn check_batch(units: &[BatchUnit], small_lines: u32) -> Result<(), BatchRefusal> {
    let first = units.first().ok_or(BatchRefusal::Empty)?;
    for u in units {
        if u.module != first.module {
            return Err(BatchRefusal::OtherModule { unit: u.id.clone() });
        }
        if u.lines > small_lines {
            return Err(BatchRefusal::TooLarge {
                unit: u.id.clone(),
                lines: u.lines,
            });
        }
        if !(u.tests_only || u.from_finding) {
            return Err(BatchRefusal::NotSmallKind { unit: u.id.clone() });
        }
    }
    Ok(())
}

/// The unit ids, one verdict slot each, in order.
pub fn verdict_slots(units: &[BatchUnit]) -> Vec<String> {
    units.iter().map(|u| u.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(id: &str, module: &str, lines: u32, tests_only: bool, from_finding: bool) -> BatchUnit {
        BatchUnit {
            id: id.into(),
            module: module.into(),
            lines,
            tests_only,
            from_finding,
        }
    }

    #[test]
    fn three_small_units_pass_with_three_slots() {
        let units = [
            unit("U-1", "m", 10, true, false),
            unit("U-2", "m", 40, false, true),
            unit("U-3", "m", 5, true, true),
        ];
        assert_eq!(check_batch(&units, 40), Ok(()));
        assert_eq!(verdict_slots(&units), vec!["U-1", "U-2", "U-3"]);
    }

    #[test]
    fn unit_above_setting_is_refused_with_lines() {
        let units = [unit("U-1", "m", 10, true, false), unit("U-2", "m", 41, true, false)];
        assert_eq!(
            check_batch(&units, 40),
            Err(BatchRefusal::TooLarge {
                unit: "U-2".into(),
                lines: 41
            })
        );
    }

    #[test]
    fn unit_of_another_module_is_refused() {
        let units = [unit("U-1", "m", 10, true, false), unit("U-2", "n", 10, true, false)];
        assert_eq!(
            check_batch(&units, 40),
            Err(BatchRefusal::OtherModule { unit: "U-2".into() })
        );
    }

    #[test]
    fn unit_of_neither_small_kind_is_refused() {
        let units = [unit("U-1", "m", 10, false, false)];
        assert_eq!(
            check_batch(&units, 40),
            Err(BatchRefusal::NotSmallKind { unit: "U-1".into() })
        );
    }

    #[test]
    fn empty_batch_is_refused() {
        assert_eq!(check_batch(&[], 40), Err(BatchRefusal::Empty));
    }
}
