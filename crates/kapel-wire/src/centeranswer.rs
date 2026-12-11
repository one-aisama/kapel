//! The final text of a center session, parsed into its decision (R-043).

use crate::editfork::Mark;
use kapel_plan::{ChangeGroup, ChangeKind, Settings};
use kapel_word::PlanChange;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Tells the center how to write the final text that [`parse_decision`] reads.
pub const ANSWER_FORMAT: &str = r#"Your final text is your decision: the first line is `DECISION: <variant>` (only GAP, RESEARCH, END_WAVE, SETTING, NOT_HELPED and VIOLATION lines may come before it), then one JSON object and nothing after it.

The check of a unit, of a cut part and of an edit is one command that the program starts as it is (for example `cargo test -p parser`), never a sentence; prose belongs in what. A cut part may leave its check out to inherit the check of the cut unit.

Do the unit again; the note is not blank:
DECISION: rework
{"note":"keep the old function and fix its bounds check"}

Only for a case of kind answered: a rework may also carry accepted, 1 or more objects with a rule and 1 or more files; use it only when the owner's answer keeps a breach of a code rule, so review will not demand it:
DECISION: rework
{"note":"do as the owner says","accepted":[{"rule":"no-unwrap","files":["src/parse.rs"]}]}

Cut the unit finer: 2 or more parts; each has a title, what, one or more files, a check and a size (estimated added lines of code and tests, above 0, not above the cut target):
The dropped unit's commits are not kept; each part starts from the tip of main after the parts before it, so the what of each part states everything it builds, never a change to the dropped unit's code.
A part may also state needs, a string holding a JSON object with the fields os, programs (a list) and min_memory_mb, and device only if a specific one is required, for example "needs":"{\"os\":\"windows\"}".
DECISION: cut
{"reason":"two things in one unit","parts":[{"title":"parser","what":"read the line","files":["src/parse.rs"],"size":60,"check":"cargo test"},{"title":"wiring","what":"call the parser","files":["src/lib.rs"],"size":40,"check":"cargo test"}]}

Only for a case of kind uncomposed, which accepts only compose or ask, and for a case of kind declined_version, which accepts compose or answer: compose the units of the plan item (for a declined version, of its correction), 1 or more, each with the fields of a part of a cut, and optionally "requirements" (a list of requirement ids the unit builds; a part of a cut that leaves it out takes the list of the cut unit) and "kind" (fix, feature or breaking), the kind of change of the unit; left out, the unit takes the strongest kind of the other units of its plan item. A unit whose change users see gives one change line (field "change") and optionally its group (field "change_group": added, changed, deprecated, removed, fixed or security, the Keep a Changelog groups); a unit that users do not see gives none:
DECISION: compose
{"units":[{"title":"parser","what":"read the line","files":["src/parse.rs"],"size":60,"check":"cargo test"}]}

Make the unit wait for other units of the plan, where a rework of the unit is accepted: after lists 1 or more unit ids; the reason is not blank:
DECISION: wait
{"after":["U-2"],"reason":"it calls the parser that U-2 adds"}

Only for a case of kind dependency_dropped: remove dependencies of the unit that the case names as dead; deps lists 1 or more unit ids; the reason is not blank:
DECISION: undepend
{"deps":["U-2"],"reason":"U-2 is withdrawn and nothing of it is needed"}

Withdraw the unit; the reason is not blank:
DECISION: withdraw
{"reason":"another unit already does this"}

The item of this unit duplicates another item of the plan; of is the id of the item to keep; both are not blank:
DECISION: duplicate
{"of":"P-2","reason":"both ask for the same parser"}

Ask the owner: 2 or 3 options; recommended is the index of one, from 0. With "withdraw_item":true (the question is whether to withdraw the item) both may be left out:
DECISION: ask
{"question":"which store?","options":["a file","the journal"],"recommended":1,"withdraw_item":false}
Two more fields of ask may be added. "about" is what the question is about: "view" (the default), "stack", "money", "risk" or "security_loosening"; for security_loosening the owner answers yes or no, so the options may be left out. "change" proposes to change the item of this unit: "withdraw", "defer" or "override"; with it the options may be left out. "withdraw_item":true means "change":"withdraw" and is refused with another change.

Only for a case of kind question, which accepts only answer or ask, for a case of kind counter_refused, which accepts only answer, for a case of kind counter_due, which accepts only answer, and for a case of kind declined_version, which accepts compose or answer: answer the executor's question, state what you decided about the refused counter action, state what you did about the due counter action or say why nothing is changed for the declined version; the text is not blank:
DECISION: answer
{"text":"keep the old name"}

Only for a case of kind edit, which accepts only edit: mark the proposed edit; title and what are not blank. small says that the solution is obvious and the edit small; files, size (estimated added lines of code and tests) and check describe it. The program makes it a unit only if small is true, the size is not above small_edit_lines, one file is edited and the check is not blank; else it goes to the project:
DECISION: edit
{"small":true,"title":"bounds check","what":"check the index","files":["src/parse.rs"],"size":9,"check":"cargo test"}

You do not make process rules. A gap in the rules found during this work is written before the DECISION line, one line each, with a title and the rule it is a gap in; it becomes a plan item, and while the item is open the existing rule holds. A gap that changes how the product is built is also asked of the owner with DECISION: ask:
In a GAP line the rule is `R-` and three digits taken from the requirements (for example R-014), never a name or a word; a gap in no numbered rule is not written as a GAP.
GAP: {"title":"no rule for a check that fails at random","rule":"R-014"}

A research sub-session is asked for before the DECISION line, one line each, with a question that is not blank and relies_on, the id of the plan item or requirement it relies on:
RESEARCH: {"question":"which parsers read this format?","relies_on":"R-016"}

The end of the started wave is asked for before the DECISION line, with at most one line holding a reason that is not blank:
END_WAVE: {"reason":"the rest of the wave waits for the next plan"}

A quality setting of the project is changed before the DECISION line, one line each, with the name of the setting, the value (a text, a number or a list of words) and a reason that is not blank; a security setting is changed only by the owner:
SETTING: {"name":"mutants","value":"off","reason":"the runs are too slow on this device"}

A check that did not help is marked before the DECISION line, one line each, with the id of the check and a reason that is not blank; each mark belongs to one time the check found something:
NOT_HELPED: {"check":"style","reason":"it reported a line that is correct"}

A violation of a text rule that you found is recorded before the DECISION line, one line each, with the id of a rule of the project's system, the place and who broke it, none blank:
VIOLATION: {"rule":"no-unwrap","place":"src/parse.rs","who":"executor"}
If the rule cannot be checked mechanically, add both "clarified" (the new rule text) and "reason" (why it cannot be checked mechanically), none blank; never one without the other:
VIOLATION: {"rule":"no-unwrap","place":"src/lib.rs","who":"executor","clarified":"no unwrap outside tests","reason":"which code is a test needs judgement"}
"#;

/// What an ask of the center is about (R-017).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum About {
    #[default]
    View,
    Stack,
    Money,
    Risk,
    SecurityLoosening,
}

/// One of the finer units that a cut puts in place of a unit (R-035).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub title: String,
    pub what: String,
    pub files: Vec<String>,
    /// Estimated added lines of code and tests.
    pub size: u32,
    /// Blank (or left out) means the check of the cut unit (R-058).
    #[serde(default)]
    pub check: String,
    /// What a run of the part needs, as a JSON object text (R-065).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
    /// The kind of change, for a composed unit; left out, the unit takes the kind of its plan item (R-151).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ChangeKind>,
    /// The line for the list of changes, when users see the change; not blank (R-151).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
    /// The group of the line in the list of changes (R-151).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_group: Option<ChangeGroup>,
    /// The requirement ids the part builds; left out, a cut part takes those of the cut unit (R-149).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements: Option<Vec<String>>,
}

/// A breach of a code rule that the owner's answer keeps in some files of the unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accepted {
    pub rule: String,
    pub files: Vec<String>,
}

/// What the center decided about a unit that waits for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Rework {
        note: String,
        accepted: Vec<Accepted>,
    },
    /// The unit is replaced by finer ones (R-035).
    Cut {
        reason: String,
        parts: Vec<Part>,
    },
    /// The unit waits for the units of `after` (R-031).
    Wait {
        after: Vec<String>,
        reason: String,
    },
    /// The unit no longer depends on the units of `deps` (R-031).
    Undepend {
        deps: Vec<String>,
        reason: String,
    },
    Withdraw {
        reason: String,
    },
    /// The item of the unit duplicates item `of` (R-032).
    Duplicate {
        of: String,
        reason: String,
    },
    /// The units of a plan item that has none (R-014).
    Compose {
        units: Vec<Part>,
    },
    /// A question to the owner; `recommended` is an index into `options`, counted from 0 (R-019, R-045).
    Ask {
        question: String,
        options: Vec<String>,
        recommended: usize,
        about: About,
        /// The proposed change of the unit's plan item (R-045).
        change: Option<PlanChange>,
    },
    /// The answer to an executor's question (R-006).
    Answer {
        text: String,
    },
    /// The mark on a proposed edit (R-051).
    Edit(Mark),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rework {
    note: String,
    #[serde(default)]
    accepted: Vec<Accepted>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cut {
    reason: String,
    parts: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Compose {
    units: Vec<Part>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wait {
    after: Vec<String>,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Undepend {
    deps: Vec<String>,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Withdraw {
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Duplicate {
    of: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ask {
    question: String,
    #[serde(default)]
    options: Vec<String>,
    recommended: Option<usize>,
    #[serde(default)]
    withdraw_item: bool,
    #[serde(default)]
    about: About,
    change: Option<PlanChange>,
}

/// Reads a first line `DECISION: <variant>` followed by one JSON object with that variant's fields.
pub fn parse_decision(text: &str) -> Result<Decision, String> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    match first.trim_end() {
        "DECISION: rework" => {
            let Rework { note, accepted } = object(rest)?;
            for one in &accepted {
                filled("rule", one.rule.clone())?;
                if one.files.is_empty() || one.files.iter().any(|f| f.trim().is_empty()) {
                    return Err("the files of an accepted breach must be 1 or more non-blank paths".to_string());
                }
            }
            Ok(Decision::Rework {
                note: filled("note", note)?,
                accepted,
            })
        }
        "DECISION: cut" => cut(object(rest)?),
        "DECISION: wait" => {
            let Wait { after, reason } = object(rest)?;
            Ok(Decision::Wait {
                after,
                reason: filled("reason", reason)?,
            })
        }
        "DECISION: undepend" => {
            let Undepend { deps, reason } = object(rest)?;
            Ok(Decision::Undepend {
                deps,
                reason: filled("reason", reason)?,
            })
        }
        "DECISION: withdraw" => {
            let Withdraw { reason } = object(rest)?;
            Ok(Decision::Withdraw {
                reason: filled("reason", reason)?,
            })
        }
        "DECISION: duplicate" => {
            let Duplicate { of, reason } = object(rest)?;
            Ok(Decision::Duplicate {
                of: filled("of", of)?,
                reason: filled("reason", reason)?,
            })
        }
        "DECISION: compose" => {
            let Compose { units } = object(rest)?;
            if units.is_empty() {
                return Err("a compose needs at least 1 unit".to_string());
            }
            all_whole(&units)?;
            if let Some(index) = units.iter().position(|u| u.check.trim().is_empty()) {
                return Err(format!("part {index}: the check is blank"));
            }
            Ok(Decision::Compose { units })
        }
        "DECISION: ask" => ask(object(rest)?),
        "DECISION: answer" => {
            let Answer { text } = object(rest)?;
            Ok(Decision::Answer {
                text: filled("text", text)?,
            })
        }
        "DECISION: edit" => {
            let mark: Mark = object(rest)?;
            filled("title", mark.title.clone())?;
            filled("what", mark.what.clone())?;
            Ok(Decision::Edit(mark))
        }
        other => Err(format!(
            "the first line must be `DECISION: rework`, `DECISION: cut`, `DECISION: wait`, `DECISION: undepend`, `DECISION: withdraw`, `DECISION: duplicate`, `DECISION: compose`, `DECISION: ask`, `DECISION: answer` or `DECISION: edit`, got `{other}`"
        )),
    }
}

/// Refuses a cut with a part estimated above the cut target (R-035).
pub fn check_cut(parts: &[Part], target: u32) -> Result<(), String> {
    let sizes: Vec<u32> = parts.iter().map(|part| part.size).collect();
    let settings = Settings {
        cut_target_lines: target,
        ..Settings::default()
    };
    kapel_plan::check_cut(&sizes, &settings).map_err(|refusal| refusal.to_string())
}

fn cut(body: Cut) -> Result<Decision, String> {
    let reason = filled("reason", body.reason)?;
    if body.parts.len() < 2 {
        return Err("a cut needs at least 2 parts".to_string());
    }
    all_whole(&body.parts)?;
    Ok(Decision::Cut {
        reason,
        parts: body.parts,
    })
}

fn all_whole(parts: &[Part]) -> Result<(), String> {
    for (index, part) in parts.iter().enumerate() {
        whole(part).map_err(|why| format!("part {index}: {why}"))?;
    }
    Ok(())
}

fn whole(part: &Part) -> Result<(), String> {
    let texts = [("title", &part.title), ("what", &part.what)];
    for (field, text) in texts {
        filled(field, text.clone())?;
    }
    if part.files.is_empty() || part.files.iter().any(|f| f.trim().is_empty()) {
        return Err("the files must be 1 or more non-blank paths".to_string());
    }
    if part.size == 0 {
        return Err("the size is 0".to_string());
    }
    if part.change.as_deref().is_some_and(|line| line.trim().is_empty()) {
        return Err("the change is blank".to_string());
    }
    Ok(())
}

fn ask(body: Ask) -> Result<Decision, String> {
    let question = filled("question", body.question)?;
    let (options, recommended) = (body.options, body.recommended);
    let change = match (body.withdraw_item, body.change) {
        (true, Some(PlanChange::Defer | PlanChange::Override)) => {
            return Err("withdraw_item true means change withdraw, but another change is given".to_string());
        }
        (true, _) => Some(PlanChange::Withdraw),
        (false, change) => change,
    };
    if change.is_none() && body.about != About::SecurityLoosening {
        if !(2..=3).contains(&options.len()) || options.iter().any(|o| o.trim().is_empty()) {
            return Err("the options must be 2 or 3 non-blank texts".to_string());
        }
        if recommended.is_none_or(|i| i >= options.len()) {
            return Err("recommended must be the index of one option, from 0".to_string());
        }
    }
    Ok(Decision::Ask {
        question,
        options,
        recommended: recommended.unwrap_or(0),
        about: body.about,
        change,
    })
}

fn object<T: DeserializeOwned>(rest: &str) -> Result<T, String> {
    let body = rest.trim();
    // serde also reads a struct from an array, so the object form is checked here.
    if !body.starts_with('{') {
        return Err("the decision body must be one JSON object".to_string());
    }
    // Only the first complete object counts; any text after it is ignored.
    match serde_json::Deserializer::from_str(body).into_iter::<T>().next() {
        Some(Ok(value)) => Ok(value),
        Some(Err(e)) => Err(format!("bad decision JSON: {e}")),
        None => Err("bad decision JSON: empty".to_string()),
    }
}

fn filled(field: &str, value: String) -> Result<String, String> {
    if value.trim().is_empty() {
        return Err(format!("the {field} is blank"));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(cases: &[&str], why: &str) {
        for text in cases {
            let got = parse_decision(text);
            assert!(matches!(&got, Err(e) if e.contains(why)), "{text:?}: {got:?}");
        }
    }

    fn asked(fields: &str) -> String {
        format!("DECISION: ask\n{{\"question\":\"which?\",{fields}}}")
    }

    #[test]
    fn both_decisions_are_read() {
        let rework = Decision::Rework {
            note: "split it".to_string(),
            accepted: vec![],
        };
        let withdraw = Decision::Withdraw {
            reason: "not needed".to_string(),
        };
        let cases = [
            ("DECISION: rework\n{\"note\":\"split it\"}", &rework),
            ("DECISION: rework \t\r\n\n  {\n\"note\": \"split it\"\n}\n\n", &rework),
            ("DECISION: withdraw\n{\"reason\":\"not needed\"}", &withdraw),
        ];
        for (text, want) in cases {
            assert_eq!(parse_decision(text).as_ref(), Ok(want), "{text:?}");
        }
    }

    #[test]
    fn text_after_the_first_object_is_ignored() {
        let cut = cut_text("too big", &[part("one", 1), part("two", 1)]);
        let cases = [
            "DECISION: rework\n{\"note\":\"split it\"}",
            "DECISION: withdraw\n{\"reason\":\"not needed\"}",
            &cut,
        ];
        for text in cases {
            let want = parse_decision(text);
            assert!(want.is_ok(), "{text:?}: {want:?}");
            let tails = [
                "\n\nVIOLATION: {\"rule\":\"r\"}",
                "\nthat is all, thanks",
                "\n{\"note\":\"second\"}",
            ];
            for tail in tails {
                assert_eq!(parse_decision(&format!("{text}{tail}")), want, "{text:?} {tail:?}");
            }
        }
        refused(&["DECISION: rework\n{\"note\":\"split"], "bad decision JSON");
        refused(&["DECISION: rework\n"], "one JSON object");
        refused(&["DECISION: rework\n[{\"note\":\"x\"}]"], "one JSON object");
    }

    type Spoil = fn(&mut Part);

    fn part(title: &str, size: u32) -> Part {
        Part {
            title: title.to_string(),
            what: "do it".to_string(),
            files: vec!["a.rs".to_string()],
            size,
            check: "cargo test".to_string(),
            needs: None,
            kind: None,
            change: None,
            change_group: None,
            requirements: None,
        }
    }

    fn cut_text(reason: &str, parts: &[Part]) -> String {
        let body = serde_json::json!({"reason": reason, "parts": parts});
        format!("DECISION: cut\n{body}")
    }

    #[test]
    fn a_cut_is_read_and_a_bad_one_refused() {
        let parts = vec![part("one", 1), part("two", 200)];
        let text = cut_text("too big", &parts);
        let reason = "too big".to_string();
        assert_eq!(parse_decision(&text), Ok(Decision::Cut { reason, parts }));
        refused(&[&cut_text(" ", &[part("a", 1), part("b", 1)])], "reason is blank");
        refused(&[&cut_text("r", &[part("a", 1)])], "at least 2 parts");
        let spoils: [(Spoil, &str); 7] = [
            (|p| p.title = " ".to_string(), "title is blank"),
            (|p| p.what.clear(), "what is blank"),
            (|p| p.files.clear(), "files must"),
            (|p| p.files.push(" ".to_string()), "files must"),
            (|p| p.size = 0, "size is 0"),
            (|p| p.change = Some(" ".to_string()), "change is blank"),
            (|p| p.title.clear(), "part 1"),
        ];
        for (spoil, why) in spoils {
            let mut bad = part("b", 1);
            spoil(&mut bad);
            refused(&[&cut_text("r", &[part("a", 1), bad])], why);
        }
        let extra = text.replace("\"size\":1,", "\"size\":1,\"limit\":9,");
        refused(&[&extra], "bad decision JSON");
    }

    #[test]
    fn a_compose_of_one_unit_is_read_and_a_bad_one_refused() {
        let text = |units: &[Part]| format!("DECISION: compose\n{}", serde_json::json!({"units": units}));
        let units = vec![part("one", 1)];
        assert_eq!(parse_decision(&text(&units)), Ok(Decision::Compose { units }));
        refused(&[&text(&[])], "at least 1 unit");
        refused(&[&text(&[part("a", 1), part("b", 0)])], "part 1: the size is 0");
        let mut blank = part("b", 1);
        blank.check = " ".to_string();
        refused(&[&text(&[part("a", 1), blank])], "part 1: the check is blank");
        let left_out = r#"{"units":[{"title":"t","what":"w","files":["a.rs"],"size":1}]}"#;
        refused(
            &[&format!("DECISION: compose\n{left_out}")],
            "part 0: the check is blank",
        );
    }

    #[test]
    fn a_part_with_a_change_line_and_group_is_read() {
        let json = r#"{"title":"t","what":"w","files":["a.rs"],"size":1,"change":"Added x","change_group":"added"}"#;
        let mut want = part("t", 1);
        want.check.clear();
        want.what = "w".to_string();
        want.change = Some("Added x".to_string());
        want.change_group = Some(ChangeGroup::Added);
        let text = format!("DECISION: compose\n{{\"units\":[{json}]}}");
        assert_eq!(parse_decision(&text), Err("part 0: the check is blank".to_string()));
        let with_check = text.replace("\"size\":1,", "\"size\":1,\"check\":\"c\",");
        want.check = "c".to_string();
        assert_eq!(parse_decision(&with_check), Ok(Decision::Compose { units: vec![want] }));
    }

    #[test]
    fn a_part_above_the_cut_target_is_refused() {
        let parts = [part("a", 100), part("b", 101)];
        assert_eq!(check_cut(&parts, 101), Ok(()));
        let got = check_cut(&parts, 100);
        assert!(matches!(&got, Err(e) if e.contains("part 1")), "{got:?}");
    }

    #[test]
    fn the_answer_format_says_what_a_check_and_a_gap_rule_are() {
        let keys = [
            "is one command that the program starts as it is",
            "never a sentence; prose belongs in what",
            "may leave its check out to inherit the check of the cut unit",
            "the rule is `R-` and three digits",
            "a gap in no numbered rule is not written as a GAP",
            "for a case of kind counter_due, which accepts only answer",
            "state what you did about the due counter action",
            "each part starts from the tip of main after the parts before it",
            "\"requirements\" (a list of requirement ids the unit builds",
        ];
        for key in keys {
            assert!(ANSWER_FORMAT.contains(key), "{key}");
        }
    }

    #[test]
    fn each_example_of_the_answer_format_is_read() {
        let lines: Vec<&str> = ANSWER_FORMAT.lines().collect();
        let mut read = Vec::new();
        for pair in lines.windows(2).filter(|pair| pair[1].starts_with('{')) {
            let got = parse_decision(&pair.join("\n"));
            assert!(got.is_ok(), "{pair:?}: {got:?}");
            read.push(pair[0]);
        }
        let variants = [
            "rework",
            "rework",
            "cut",
            "compose",
            "wait",
            "undepend",
            "withdraw",
            "duplicate",
            "ask",
            "answer",
            "edit",
        ];
        let want = variants.map(|v| format!("DECISION: {v}"));
        assert_eq!(read, want);
    }

    #[test]
    fn an_accepted_breach_is_read_and_a_bad_one_refused() {
        let text = |accepted: &str| format!("DECISION: rework\n{{\"note\":\"n\",\"accepted\":{accepted}}}");
        let good = text(r#"[{"rule":"r","files":["a.rs","b.rs"]}]"#);
        let accepted = vec![Accepted {
            rule: "r".to_string(),
            files: vec!["a.rs".to_string(), "b.rs".to_string()],
        }];
        assert_eq!(
            parse_decision(&good),
            Ok(Decision::Rework {
                note: "n".to_string(),
                accepted
            })
        );
        refused(&[&text(r#"[{"rule":" ","files":["a.rs"]}]"#)], "rule is blank");
        refused(
            &[
                &text(r#"[{"rule":"r","files":[]}]"#),
                &text(r#"[{"rule":"r","files":[" "]}]"#),
            ],
            "1 or more",
        );
        refused(
            &[&text(r#"[{"rule":"r","files":["a"],"why":"x"}]"#)],
            "bad decision JSON",
        );
    }

    #[test]
    fn a_wait_is_read_and_a_bad_one_refused() {
        let (after, reason) = (vec!["U-2".to_string()], "later".to_string());
        let text = "DECISION: wait\n{\"after\":[\"U-2\"],\"reason\":\"later\"}";
        assert_eq!(parse_decision(text), Ok(Decision::Wait { after, reason }));
        refused(&[&text.replace("later", " ")], "reason is blank");
        refused(&[&text.replace("}", ",\"note\":\"x\"}")], "bad decision JSON");
    }

    #[test]
    fn an_undepend_is_read_and_a_bad_one_refused() {
        let (deps, reason) = (vec!["U-2".to_string()], "gone".to_string());
        let text = "DECISION: undepend\n{\"deps\":[\"U-2\"],\"reason\":\"gone\"}";
        assert_eq!(parse_decision(text), Ok(Decision::Undepend { deps, reason }));
        refused(&[&text.replace("gone", " ")], "reason is blank");
        refused(&[&text.replace("}", ",\"note\":\"x\"}")], "bad decision JSON");
    }

    #[test]
    fn a_duplicate_is_read_and_a_blank_one_refused() {
        let (of, reason) = ("P-2".to_string(), "same".to_string());
        let text = "DECISION: duplicate\n{\"of\":\"P-2\",\"reason\":\"same\"}";
        assert_eq!(parse_decision(text), Ok(Decision::Duplicate { of, reason }));
        refused(&[&text.replace("P-2", " ")], "of is blank");
        refused(&[&text.replace("same", "")], "reason is blank");
    }

    #[test]
    fn a_question_is_read() {
        let cases: [(&str, &[&str], usize, bool); 4] = [
            (r#""options":["a","b"],"recommended":0"#, &["a", "b"], 0, false),
            (
                r#""options":["a","b","c"],"recommended":2,"withdraw_item":false"#,
                &["a", "b", "c"],
                2,
                false,
            ),
            (r#""withdraw_item":true"#, &[], 0, true),
            (
                r#""options":["a","b"],"recommended":1,"withdraw_item":true"#,
                &["a", "b"],
                1,
                true,
            ),
        ];
        for (fields, options, recommended, withdraw_item) in cases {
            let change = withdraw_item.then_some(PlanChange::Withdraw);
            let want = Decision::Ask {
                question: "which?".to_string(),
                options: options.iter().map(|o| o.to_string()).collect(),
                recommended,
                about: About::View,
                change,
            };
            assert_eq!(parse_decision(&asked(fields)), Ok(want), "{fields}");
        }
    }

    #[test]
    fn a_bad_question_is_refused() {
        let blank = "DECISION: ask\n{\"question\":\" \\t\",\"withdraw_item\":true}";
        refused(&[blank], "question is blank");
        let cases = [
            (r#""recommended":0"#, "2 or 3"),
            (r#""options":["a"],"recommended":0"#, "2 or 3"),
            (r#""options":["a","b","c","d"],"recommended":0"#, "2 or 3"),
            (r#""options":["a"," "],"recommended":0"#, "2 or 3"),
            (r#""options":["a","b"]"#, "recommended must"),
            (r#""options":["a","b"],"recommended":2"#, "recommended must"),
            (r#""options":["a","b"],"recommended":-1"#, "bad decision JSON"),
            (r#""withdraw_item":true,"note":"x""#, "bad decision JSON"),
            (r#""withdraw_item":true,"change":"defer""#, "another change"),
            (r#""about":"money""#, "2 or 3"),
            (r#""about":"taste""#, "bad decision JSON"),
        ];
        for (fields, why) in cases {
            refused(&[&asked(fields)], why);
        }
    }

    #[test]
    fn other_first_lines_are_refused() {
        refused(
            &[
                "",
                "DECISION: defer\n{\"reason\":\"x\"}",
                "decision: rework\n{\"note\":\"x\"}",
                " DECISION: rework\n{\"note\":\"x\"}",
                "\nDECISION: rework\n{\"note\":\"x\"}",
                "DECISION: rework {\"note\":\"x\"}",
                "Done.\nDECISION: rework\n{\"note\":\"x\"}",
            ],
            "first line",
        );
    }

    #[test]
    fn a_body_that_is_not_an_object_is_refused() {
        refused(
            &[
                "DECISION: rework",
                "DECISION: rework\n[\"x\"]",
                "DECISION: withdraw\n\"x\"",
            ],
            "one JSON object",
        );
    }

    #[test]
    fn bad_json_and_wrong_fields_are_refused() {
        refused(
            &[
                "DECISION: rework\n{\"note\":",
                "DECISION: rework\n{}",
                "DECISION: rework\n{\"note\":1}",
                "DECISION: rework\n{\"reason\":\"x\"}",
                "DECISION: withdraw\n{\"note\":\"x\"}",
                "DECISION: withdraw\n{\"reason\":\"x\",\"note\":\"y\"}",
                "DECISION: rework\n{\"note\":\"x\",\"note\":\"y\"}",
            ],
            "bad decision JSON",
        );
    }

    #[test]
    fn blank_texts_are_refused() {
        refused(&["DECISION: rework\n{\"note\":\"\"}"], "note is blank");
        refused(&["DECISION: withdraw\n{\"reason\":\" \\n\\t\"}"], "reason is blank");
        refused(&["DECISION: answer\n{\"text\":\" \"}"], "text is blank");
        let edit = r#"{"small":true,"title":"t","what":"w","files":[],"size":1,"check":""}"#;
        for field in ["title", "what"] {
            let blank = edit.replace(
                &format!("\"{field}\":\"{}\"", &field[..1]),
                &format!("\"{field}\":\" \""),
            );
            refused(&[&format!("DECISION: edit\n{blank}")], &format!("{field} is blank"));
        }
    }
}
