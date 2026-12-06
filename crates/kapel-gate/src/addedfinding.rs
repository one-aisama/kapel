//! A finding of an added reviewer question must name a rule or a requirement (R-147).

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

fn has_whole_word(line: &str, id: &str) -> bool {
    line.match_indices(id).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + id.len()..].chars().next();
        !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
    })
}

/// Finding lines start with `Q <question id>:`; each body (after the first ':') must hold a known id as a whole word.
/// Err gives the refused lines; other lines are ignored.
pub fn check_added_findings(text: &str, known_ids: &[String]) -> Result<(), Vec<String>> {
    let refused: Vec<String> = text
        .lines()
        .filter_map(|l| {
            l.split_once(':')
                .filter(|(h, _)| l.starts_with("Q ") && h.len() > 2)
                .map(|(_, body)| (l, body))
        })
        .filter(|(_, body)| !known_ids.iter().any(|id| !id.is_empty() && has_whole_word(body, id)))
        .map(|(l, _)| l.to_string())
        .collect();
    if refused.is_empty() { Ok(()) } else { Err(refused) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> Vec<String> {
        vec!["sec-sensitive".to_string(), "R-147".to_string()]
    }

    #[test]
    fn accepted_with_a_rule_id() {
        let t = "Q tests-boundary: input is not checked, breaks sec-sensitive.";
        assert_eq!(check_added_findings(t, &ids()), Ok(()));
    }

    #[test]
    fn accepted_with_a_requirement_id() {
        let t = "Q tests-boundary: see (R-147) for the case";
        assert_eq!(check_added_findings(t, &ids()), Ok(()));
    }

    #[test]
    fn refused_without_an_id() {
        let t = "Q tests-boundary: looks weak";
        assert_eq!(check_added_findings(t, &ids()), Err(vec![t.to_string()]));
    }

    #[test]
    fn refused_with_an_id_only_part_of_a_word() {
        let t = "Q tests-boundary: see R-1470 and xsec-sensitive";
        assert_eq!(check_added_findings(t, &ids()), Err(vec![t.to_string()]));
    }

    #[test]
    fn refused_when_only_the_question_id_is_known() {
        let t = "Q question-tests: looks weak";
        let known = vec!["question-tests".to_string()];
        assert_eq!(check_added_findings(t, &known), Err(vec![t.to_string()]));
    }

    #[test]
    fn ordinary_text_is_ignored() {
        let t = "The change is fine.\nQuestion: is it? no id here\nQ is a letter";
        assert_eq!(check_added_findings(t, &ids()), Ok(()));
    }
}
