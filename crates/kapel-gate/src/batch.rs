//! One review for a batch of small units of one module, one verdict each (R-057).

use crate::reviewtask::parse_verdict;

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

/// A unit id with its verdict (passed, reasons), if the answer holds a readable one.
pub type UnitVerdict = (String, Option<(bool, String)>);

/// Reads the answer of a batch reviewer: one entry per id, in order. A unit's verdict is the one
/// under its only `UNIT <id>` or `## UNIT <id>` line; a missing, repeated or unreadable block
/// gives none (R-058).
pub fn parse_batch_verdicts(answer: &str, ids: &[String]) -> Vec<UnitVerdict> {
    let mut blocks: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in answer.lines() {
        if let Some(id) = line.strip_prefix("## ").unwrap_or(line).strip_prefix("UNIT ") {
            blocks.push((id.trim_end(), Vec::new()));
        } else if let Some((_, body)) = blocks.last_mut() {
            body.push(line);
        }
    }
    let verdict = |id: &String| {
        let mut own = blocks.iter().filter(|(found, _)| found == id);
        match (own.next(), own.next()) {
            (Some((_, body)), None) => parse_verdict(&body.join("\n")),
            _ => None,
        }
    };
    ids.iter().map(|id| (id.clone(), verdict(id))).collect()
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

    fn read(answer: &str) -> Vec<UnitVerdict> {
        parse_batch_verdicts(answer, &["U-1".into(), "U-2".into(), "U-3".into()])
    }

    fn got(id: &str, passed: bool, reasons: &str) -> UnitVerdict {
        (id.into(), Some((passed, reasons.into())))
    }

    #[test]
    fn three_units_get_three_verdicts_in_the_order_of_the_ids() {
        let answer = "Done.\nUNIT U-2\nVERDICT: fail\ntoo complex\nUNIT U-1\nVERDICT: pass\nsmall\n\nUNIT U-3\r\nVERDICT: pass\r\n";
        let want = [
            got("U-1", true, "small"),
            got("U-2", false, "too complex"),
            got("U-3", true, ""),
        ];
        assert_eq!(read(answer), want);
    }

    #[test]
    fn a_missing_unreadable_or_repeated_verdict_is_none() {
        let answer = "UNIT U-1\nVERDICT: pass\nUNIT U-2\nlooks fine\nVERDICT: pass";
        let none = |id: &str| (id.to_string(), None);
        assert_eq!(read(answer), [got("U-1", true, ""), none("U-2"), none("U-3")]);
        let twice = "UNIT U-1\nVERDICT: pass\nUNIT U-1\nVERDICT: fail";
        assert_eq!(read(twice), [none("U-1"), none("U-2"), none("U-3")]);
    }

    #[test]
    fn the_header_style_of_the_prompt_gives_a_verdict_too() {
        let answer =
            "## UNIT U-1\nVERDICT: pass\nsmall\n## UNIT U-2\r\nVERDICT: fail\r\ncomplex\nUNIT U-3\nVERDICT: pass";
        let want = [
            got("U-1", true, "small"),
            got("U-2", false, "complex"),
            got("U-3", true, ""),
        ];
        assert_eq!(read(answer), want);
        let twice = "## UNIT U-1\nVERDICT: pass\nUNIT U-1\nVERDICT: fail";
        assert_eq!(read(twice)[0], ("U-1".to_string(), None));
    }

    #[test]
    fn empty_batch_is_refused() {
        assert_eq!(check_batch(&[], 40), Err(BatchRefusal::Empty));
    }
}
