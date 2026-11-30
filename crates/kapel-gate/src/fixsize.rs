//! Size verdict with the tolerance for the fix round after a failed review (R-035).

/// The numbers a size verdict is computed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeFacts {
    pub lines: u32,
    pub limit: u32,
    pub tolerance: u32,
    pub fix_round_after_failed_review: bool,
}

/// The size verdict of a unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeVerdict {
    Within,
    WithinTolerance { excess: u32 },
    Red { excess: u32 },
}

/// The journal entry for an excess that the tolerance allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToleranceRecord {
    pub excess: u32,
    pub reason: String,
}

impl SizeVerdict {
    /// A record for `WithinTolerance` with a non-blank reason; otherwise `None`.
    pub fn record(&self, reason: &str) -> Option<ToleranceRecord> {
        match self {
            SizeVerdict::WithinTolerance { excess } if !reason.trim().is_empty() => {
                Some(ToleranceRecord {
                    excess: *excess,
                    reason: reason.to_string(),
                })
            }
            _ => None,
        }
    }
}

/// Only the fix round after a failed review may exceed the limit, by the tolerance.
pub fn size_verdict(f: &SizeFacts) -> SizeVerdict {
    if f.lines <= f.limit {
        return SizeVerdict::Within;
    }
    let excess = f.lines - f.limit;
    if f.fix_round_after_failed_review && excess <= f.tolerance {
        SizeVerdict::WithinTolerance { excess }
    } else {
        SizeVerdict::Red { excess }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(lines: u32, fix: bool) -> SizeFacts {
        SizeFacts {
            lines,
            limit: 150,
            tolerance: 20,
            fix_round_after_failed_review: fix,
        }
    }

    #[test]
    fn within_limit() {
        assert_eq!(size_verdict(&facts(150, false)), SizeVerdict::Within);
    }

    #[test]
    fn fix_round_at_tolerance_passes() {
        assert_eq!(
            size_verdict(&facts(170, true)),
            SizeVerdict::WithinTolerance { excess: 20 }
        );
    }

    #[test]
    fn one_line_beyond_tolerance_is_red() {
        assert_eq!(
            size_verdict(&facts(171, true)),
            SizeVerdict::Red { excess: 21 }
        );
    }

    #[test]
    fn same_excess_outside_fix_round_is_red() {
        assert_eq!(
            size_verdict(&facts(160, false)),
            SizeVerdict::Red { excess: 10 }
        );
    }

    #[test]
    fn record_needs_a_reason() {
        let v = SizeVerdict::WithinTolerance { excess: 5 };
        assert_eq!(v.record("  "), None);
        let r = v.record("review fix");
        assert_eq!(r.map(|r| r.excess), Some(5));
        assert_eq!(SizeVerdict::Within.record("x"), None);
    }
}
