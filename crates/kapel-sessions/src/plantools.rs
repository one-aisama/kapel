//! Kapel's plan, task and result tools of a session: it reads its plan and task and claims a result (R-005, R-015).

use kapel_plan::PlanFile;
use serde_json::{Value, json};

use crate::note::Notes;
use crate::toolserver::{ToolSet, ToolSpec};

/// What a session is given: its unit (none for a center), the plan text, the task text and its notes.
#[derive(Debug, Clone)]
pub struct SessionBrief {
    pub unit: Option<String>,
    pub plan: String,
    pub task: String,
    pub notes: Notes,
}

/// The plan text of a session: the wave, then the unit's item and area, or without a unit all items.
pub fn brief_of(plan: &PlanFile, unit: Option<&str>) -> String {
    let mut lines = vec![format!("wave {}", plan.wave)];
    let Some(id) = unit else {
        lines.push("items:".into());
        lines.extend(plan.items.iter().map(|i| format!("- {}: {}", i.id, i.title)));
        return lines.join("\n");
    };
    let Some(unit) = plan.units.iter().find(|u| u.id == id) else {
        lines.push(format!("unit {id} is not in the plan"));
        return lines.join("\n");
    };
    if let Some(item) = plan.items.iter().find(|i| i.id == unit.item) {
        lines.push(format!("item {}: {}", item.id, item.title));
        lines.push(format!("requirements: {}", item.parent.join(", ")));
    }
    lines.push("units of the item:".into());
    let siblings = plan.units.iter().filter(|u| u.item == unit.item);
    lines.extend(siblings.map(|u| format!("- {}: {}", u.id, u.title)));
    lines.push(format!("area of responsibility of {id}: {}", unit.files.join(", ")));
    lines.join("\n")
}

/// The tools `plan`, `task` and `result` over the brief of one session.
#[derive(Debug, Clone)]
pub struct PlanTools(pub SessionBrief);

impl PlanTools {
    /// The task text, unless the call names a unit the session was not given.
    fn task(&self, arguments: &Value) -> Result<String, String> {
        match arguments.get("unit").filter(|u| !u.is_null()) {
            Some(asked) => self.given("task_refused", asked).map(|_| self.0.task.clone()),
            None => Ok(self.0.task.clone()),
        }
    }

    /// Takes the claim of a commit for the given unit.
    fn result(&self, arguments: &Value) -> Result<String, String> {
        let asked = &arguments["unit"];
        let unit = self.given("result_refused", asked)?;
        let commit = arguments["commit"].as_str().unwrap_or_default();
        if commit.trim().is_empty() {
            return Err(self.refuse("result_refused", asked, "the commit is blank".into()));
        }
        let data = json!({"unit": unit, "commit": commit});
        self.0.notes.add("result_claimed", data);
        Ok("commit your work and end the turn, the program reads the commit itself".into())
    }

    /// The given unit, if it is the asked one; otherwise a noted refusal of this kind.
    fn given(&self, kind: &str, asked: &Value) -> Result<&str, String> {
        let reason = match self.0.unit.as_deref() {
            Some(unit) if asked.as_str() == Some(unit) => return Ok(unit),
            Some(unit) => format!("the session was given unit {unit}, not {asked}"),
            None => format!("the session was given no unit, so not {asked}"),
        };
        Err(self.refuse(kind, asked, reason))
    }

    /// Notes a refusal and gives back its reason.
    fn refuse(&self, kind: &str, asked: &Value, reason: String) -> String {
        self.0.notes.add(kind, json!({"unit": asked, "reason": reason}));
        reason
    }
}

impl ToolSet for PlanTools {
    fn list(&self) -> Vec<ToolSpec> {
        let spec = |name: &str, description: &str, properties: Value| ToolSpec {
            name: name.into(),
            description: description.into(),
            input_schema: json!({"type": "object", "properties": properties}),
        };
        let claim = json!({"unit": {"type": "string"}, "commit": {"type": "string"}});
        let mut result = spec("result", "Hand in the result of your unit.", claim);
        result.input_schema["required"] = json!(["unit", "commit"]);
        vec![
            spec("plan", "The plan of this session.", json!({})),
            spec("task", "The task of this session.", json!({"unit": {"type": "string"}})),
            result,
        ]
    }

    fn call(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
        match name {
            "plan" => Ok(self.0.plan.clone()),
            "task" => self.task(arguments),
            "result" => self.result(arguments),
            _ => Err(format!("unknown tool: {name}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use kapel_plan::{PlanError, parse_plan};

    use super::*;
    use crate::toolserver::respond;

    const PLAN: &str = r#"
wave = 3
item = [{ id = "P-001", title = "First", parent = ["R-005", "R-015"], wave = 3 }]
unit = [
  { id = "U-001", item = "P-001", title = "One", files = ["a.rs", "b.rs"], size = 10, what = "one" },
  { id = "U-002", item = "P-001", title = "Two", files = ["c.rs"], size = 10, what = "two" },
]
"#;

    /// Calls one tool of a session with this unit: the text, whether it is an error, and the notes.
    fn ask(unit: Option<&str>, name: &str, arguments: Value) -> (String, bool, Vec<(String, Value)>) {
        let notes = Notes::default();
        let brief = SessionBrief {
            unit: unit.map(Into::into),
            plan: "the plan".into(),
            task: "the task".into(),
            notes: notes.clone(),
        };
        let params = json!({"name": name, "arguments": arguments});
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
        let answer = respond(&mut [Box::new(PlanTools(brief))], &message);
        let result = &answer["result"];
        let text = result["content"][0]["text"].as_str().unwrap_or_default().to_string();
        let notes = notes.take().into_iter().map(|n| (n.kind, n.data)).collect();
        (text, result["isError"] == true, notes)
    }

    #[test]
    fn brief_of_a_unit_and_of_a_center() -> Result<(), PlanError> {
        let plan = parse_plan(PLAN)?;
        let unit = "wave 3\nitem P-001: First\nrequirements: R-005, R-015\nunits of the item:\n\
            - U-001: One\n- U-002: Two\narea of responsibility of U-001: a.rs, b.rs";
        assert_eq!(brief_of(&plan, Some("U-001")), unit);
        assert_eq!(brief_of(&plan, None), "wave 3\nitems:\n- P-001: First");
        Ok(())
    }

    #[test]
    fn plan_and_own_task_are_returned() {
        assert_eq!(ask(None, "plan", json!({})), ("the plan".into(), false, vec![]));
        let task = ("the task".to_string(), false, vec![]);
        assert_eq!(ask(None, "task", json!({})), task);
        assert_eq!(ask(Some("U-001"), "task", json!({})), task);
        assert_eq!(ask(Some("U-001"), "task", json!({"unit": "U-001"})), task);
    }

    #[test]
    fn task_of_another_unit_is_refused_with_a_note() {
        let cases = [
            (Some("U-001"), "U-009", "given unit U-001"),
            (None, "U-001", "given no unit"),
        ];
        for (given, unit, why) in cases {
            let (text, error, notes) = ask(given, "task", json!({"unit": unit}));
            assert!(error && text.contains(why), "{text}");
            let data = json!({"unit": unit, "reason": text});
            assert_eq!(notes, [("task_refused".to_string(), data)]);
        }
    }

    #[test]
    fn result_of_the_given_unit_is_claimed() {
        let claim = json!({"unit": "U-001", "commit": "abc"});
        let (text, error, notes) = ask(Some("U-001"), "result", claim.clone());
        assert!(!error && text.contains("commit your work and end the turn"), "{text}");
        assert_eq!(notes, [("result_claimed".to_string(), claim)]);
    }

    #[test]
    fn refused_result_is_noted() {
        let cases = [
            (Some("U-001"), "U-009", "abc", "given unit U-001"),
            (None, "U-001", "abc", "given no unit"),
            (Some("U-001"), "U-001", " \t", "commit is blank"),
        ];
        for (given, unit, commit, why) in cases {
            let (text, error, notes) = ask(given, "result", json!({"unit": unit, "commit": commit}));
            assert!(error && text.contains(why), "{text}");
            let data = json!({"unit": unit, "reason": text});
            assert_eq!(notes, [("result_refused".to_string(), data)]);
        }
    }
}
