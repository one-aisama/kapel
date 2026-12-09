//! Reviewer task with the plan item and parent requirement texts (R-057).

use crate::review::{REVIEW_QUESTION, STYLE_NOTE};

/// One parent requirement: its id and full text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentText {
    pub id: String,
    pub text: String,
}

/// The plan item has no parent requirement to review against.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoParents;

/// A question added by the project's system, asked besides the main review question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedQuestion {
    pub id: String,
    pub text: String,
}

/// Task text for the reviewer: question, unit title, item title, parents in order.
pub fn build_review_task(unit_title: &str, item_title: &str, parents: &[ParentText]) -> Result<String, NoParents> {
    build_review_task_with(unit_title, item_title, parents, &[], &[])
}

/// The review task plus the added questions and the security rules (R-147); an empty list adds no section.
pub fn build_review_task_with(
    unit_title: &str,
    item_title: &str,
    parents: &[ParentText],
    questions: &[AddedQuestion],
    security_rules: &[(String, String)],
) -> Result<String, NoParents> {
    if parents.is_empty() {
        return Err(NoParents);
    }
    let mut task = format!("{REVIEW_QUESTION}\n{STYLE_NOTE}\nUnit: {unit_title}\nPlan item: {item_title}\n");
    for p in parents {
        task.push_str(&format!("Parent {}: {}\n", p.id, p.text));
    }
    if !questions.is_empty() {
        task.push_str("Additional questions:\n");
        for q in questions {
            task.push_str(&format!("{}: {}\n", q.id, q.text));
        }
        task.push_str("Each finding of an additional question must name a rule id or a requirement id.\n");
        task.push_str("Write each such finding on its own line as `Q <question id>: <finding>`.\n");
    }
    if !security_rules.is_empty() {
        task.push_str("Security rules:\n");
        for (id, text) in security_rules {
            task.push_str(&format!("{id}: {text}\n"));
        }
    }
    Ok(task)
}

/// The line that limits a reviewer to the rules picked for the unit; no ids give no line.
pub fn rules_line(ids: &[&str]) -> String {
    if ids.is_empty() {
        return String::new();
    }
    format!(
        "Rules that apply to this unit: {}; any other rule is not to be demanded.\n",
        ids.join(", ")
    )
}

/// A breach the owner accepted: the rule, the files it is accepted at, and who said so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub rule: String,
    pub files: Vec<String>,
    pub word: String,
}

/// One line per accepted breach; an empty list gives an empty string.
pub fn accepted_section(accepted: &[Accepted]) -> String {
    accepted
        .iter()
        .map(|a| {
            format!(
                "Accepted by the owner ({}): {} at {} - not to be demanded\n",
                a.word,
                a.rule,
                a.files.join(", ")
            )
        })
        .collect()
}

/// Like `rules_line`, but a rule the owner accepted is written with the files it is not demanded at.
pub fn rules_line_except(ids: &[&str], accepted: &[Accepted]) -> String {
    if ids.is_empty() {
        return String::new();
    }
    let written: Vec<String> = ids
        .iter()
        .map(|id| match accepted.iter().find(|a| a.rule == *id) {
            Some(a) => format!("{id} (not at {})", a.files.join(", ")),
            None => (*id).to_string(),
        })
        .collect();
    format!(
        "Rules that apply to this unit: {}; any other rule is not to be demanded.\n",
        written.join(", ")
    )
}

/// The titles of later units that depend on this one; no titles give an empty string.
pub fn dependents_section(titles: &[&str]) -> String {
    if titles.is_empty() {
        return String::new();
    }
    format!(
        "Later units that depend on this one (do not demand their work): {}\n",
        titles.join("; ")
    )
}

/// Text appended to a review task: the range under review and the answer format.
pub fn answer_section(base: &str, commit: &str) -> String {
    format!(
        "The change under review is the commit range `{base}..{commit}`.\n\
         The first line of your answer must be exactly `VERDICT: pass` or `VERDICT: fail`; the reasons follow it.\n\
         Write each non-blocking finding on a line of its own, exactly as \
         `FINDING: <file> | <estimated added lines> | <what> | <way of checking or ->`.\n"
    )
}

/// Reads a reviewer's answer: (passed, reasons), or None when the first line is not a verdict (R-058).
pub fn parse_verdict(text: &str) -> Option<(bool, String)> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let passed = match first.trim_end() {
        "VERDICT: pass" => true,
        "VERDICT: fail" => false,
        _ => return None,
    };
    Some((passed, rest.trim().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent(id: &str, text: &str) -> ParentText {
        ParentText {
            id: id.into(),
            text: text.into(),
        }
    }

    #[test]
    fn task_holds_question_titles_and_parents() {
        let ps = [parent("R-1", "first text"), parent("R-2", "second text")];
        let t = build_review_task("the unit", "the item", &ps).unwrap();
        assert!(t.contains(REVIEW_QUESTION));
        assert!(t.contains("the unit"));
        assert!(t.contains("the item"));
        assert!(t.contains("R-1") && t.contains("first text"));
        assert!(t.contains("R-2") && t.contains("second text"));
    }

    #[test]
    fn task_says_style_is_not_assessed_after_the_question() {
        let ps = [parent("R-1", "first text")];
        let t = build_review_task("u", "i", &ps).unwrap();
        let q = t.find(REVIEW_QUESTION).unwrap();
        let s = t.find(STYLE_NOTE).unwrap();
        assert!(q < s);
        assert!(s < t.find("Parent R-1").unwrap());
    }

    #[test]
    fn empty_parents_refused() {
        assert_eq!(build_review_task("u", "i", &[]), Err(NoParents));
    }

    #[test]
    fn answer_section_names_range_and_format() {
        let s = answer_section("abc123", "def456");
        assert!(s.contains("`abc123..def456`"));
        assert!(s.contains("first line"));
        assert!(s.contains("`VERDICT: pass`") && s.contains("`VERDICT: fail`"));
        assert!(s.contains("`FINDING: <file> | <estimated added lines> | <what> | <way of checking or ->`"));
    }

    #[test]
    fn verdict_pass_and_fail_with_reasons() {
        let pass = parse_verdict("VERDICT: pass\n\nsmall enough\nno extras\n\n");
        assert_eq!(pass, Some((true, "small enough\nno extras".into())));
        let fail = parse_verdict("VERDICT: fail\ntoo complex");
        assert_eq!(fail, Some((false, "too complex".into())));
    }

    #[test]
    fn verdict_without_reasons() {
        assert_eq!(parse_verdict("VERDICT: pass"), Some((true, String::new())));
        assert_eq!(parse_verdict("VERDICT: fail\n \n"), Some((false, String::new())));
    }

    #[test]
    fn verdict_trailing_whitespace_ignored() {
        assert_eq!(parse_verdict("VERDICT: pass \t\r\nok\r\n"), Some((true, "ok".into())));
        assert_eq!(parse_verdict("VERDICT: fail\r"), Some((false, String::new())));
    }

    #[test]
    fn unreadable_verdict_is_none() {
        let texts = [
            "",
            "verdict: pass",
            "VERDICT: Pass",
            "VERDICT: pass with notes",
            "VERDICT: passed",
            "\nVERDICT: pass",
            "Review done.\nVERDICT: pass",
            " VERDICT: pass",
            "**VERDICT: pass**",
            "# VERDICT: pass",
            "```\nVERDICT: pass\n```",
        ];
        for text in texts {
            assert_eq!(parse_verdict(text), None, "{text:?}");
        }
    }

    #[test]
    fn rules_line_lists_only_the_picked_ids() {
        let line = rules_line(&["a", "b"]);
        assert_eq!(
            line,
            "Rules that apply to this unit: a, b; any other rule is not to be demanded.\n"
        );
        assert_eq!(rules_line(&[]), "");
    }

    fn accepted(rule: &str, files: &[&str]) -> Accepted {
        Accepted {
            rule: rule.into(),
            files: files.iter().map(|f| (*f).into()).collect(),
            word: "ok".into(),
        }
    }

    #[test]
    fn accepted_section_has_a_line_per_entry() {
        let list = [accepted("R-1", &["a.rs", "b.rs"]), accepted("R-2", &["c.rs"])];
        assert_eq!(
            accepted_section(&list),
            "Accepted by the owner (ok): R-1 at a.rs, b.rs - not to be demanded\n\
             Accepted by the owner (ok): R-2 at c.rs - not to be demanded\n"
        );
        assert_eq!(accepted_section(&[]), "");
    }

    #[test]
    fn rules_line_except_marks_only_accepted_rules() {
        let line = rules_line_except(&["a", "b"], &[accepted("a", &["x.rs", "y.rs"])]);
        assert_eq!(
            line,
            "Rules that apply to this unit: a (not at x.rs, y.rs), b; any other rule is not to be demanded.\n"
        );
        assert_eq!(rules_line_except(&["a"], &[]), rules_line(&["a"]));
        assert_eq!(rules_line_except(&[], &[accepted("a", &["x.rs"])]), "");
    }

    #[test]
    fn dependents_section_lists_titles() {
        assert_eq!(
            dependents_section(&["One", "Two"]),
            "Later units that depend on this one (do not demand their work): One; Two\n"
        );
        assert_eq!(dependents_section(&[]), "");
    }

    #[test]
    fn parent_order_kept() {
        let ps = [parent("R-9", "nine"), parent("R-1", "one")];
        let t = build_review_task("u", "i", &ps).unwrap();
        assert!(t.find("R-9").unwrap() < t.find("R-1").unwrap());
    }

    #[test]
    fn no_added_items_keep_the_old_text() {
        let ps = [parent("R-1", "one")];
        let old = build_review_task("u", "i", &ps).unwrap();
        assert_eq!(build_review_task_with("u", "i", &ps, &[], &[]).unwrap(), old);
        assert!(!old.contains("Additional questions") && !old.contains("Security rules"));
    }

    #[test]
    fn questions_and_rules_appear_in_order() {
        let ps = [parent("R-1", "one")];
        let qs = [
            AddedQuestion {
                id: "q-b".into(),
                text: "second asked".into(),
            },
            AddedQuestion {
                id: "q-a".into(),
                text: "first asked".into(),
            },
        ];
        let rules = [
            ("sec-2".to_string(), "rule two".to_string()),
            ("sec-1".to_string(), "rule one".to_string()),
        ];
        let t = build_review_task_with("u", "i", &ps, &qs, &rules).unwrap();
        let pos = |s: &str| t.find(s).unwrap();
        assert!(pos("Parent R-1") < pos("Additional questions"));
        assert!(pos("q-b: second asked") < pos("q-a: first asked"));
        assert!(pos("q-a: first asked") < pos("Security rules"));
        assert!(pos("sec-2: rule two") < pos("sec-1: rule one"));
        assert!(t.contains("must name a rule id or a requirement id"));
        assert!(t.contains("`Q <question id>: <finding>`"));
    }

    #[test]
    fn an_empty_list_adds_no_section() {
        let ps = [parent("R-1", "one")];
        let qs = [AddedQuestion {
            id: "q".into(),
            text: "t".into(),
        }];
        let only_q = build_review_task_with("u", "i", &ps, &qs, &[]).unwrap();
        assert!(only_q.contains("Additional questions") && !only_q.contains("Security rules"));
        let rules = [("s".to_string(), "t".to_string())];
        let only_r = build_review_task_with("u", "i", &ps, &[], &rules).unwrap();
        assert!(only_r.contains("Security rules") && !only_r.contains("Additional questions"));
    }
}
