//! Test outcomes read from the output of a gate step: the lines `test-outcome: <name> | pass` or `| fail` (R-150).

/// The outcomes in `output`, in order, as the test name and whether it passed. Other lines are
/// ignored, and so is a line whose name or word is blank or not `pass` or `fail`.
pub fn parse_outcomes(output: &str) -> Vec<(String, bool)> {
    let lines = output.lines().filter_map(|line| line.strip_prefix("test-outcome:"));
    let parsed = lines.filter_map(|rest| {
        let (name, word) = rest.rsplit_once('|')?;
        let pass = match word.trim() {
            "pass" => true,
            "fail" => false,
            _ => return None,
        };
        let name = name.trim();
        (!name.is_empty()).then(|| (name.to_string(), pass))
    });
    parsed.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_and_fail_lines_are_read_in_order_and_others_ignored() {
        let output = "noise\ntest-outcome: a::b | pass\nfinding: x | y\ntest-outcome: c | fail\n";
        assert_eq!(
            parse_outcomes(output),
            [("a::b".to_string(), true), ("c".to_string(), false)]
        );
    }

    #[test]
    fn a_blank_name_or_an_unknown_word_or_no_bar_is_ignored() {
        let output = "test-outcome:  | pass\ntest-outcome: a | maybe\ntest-outcome: a\ntest-outcome: | fail\n";
        assert!(parse_outcomes(output).is_empty());
    }

    #[test]
    fn a_bar_inside_the_name_stays_in_it() {
        assert_eq!(
            parse_outcomes("test-outcome: a | b | fail"),
            [("a | b".to_string(), false)]
        );
    }
}
