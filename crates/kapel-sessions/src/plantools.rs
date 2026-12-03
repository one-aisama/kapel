//! Kapel's plan and task tools of a session: it reads its plan and its task and no other (R-005, R-015).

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

/// The tools `plan` and `task` over the brief of one session.
#[derive(Debug, Clone)]
pub struct PlanTools(pub SessionBrief);

impl PlanTools {
    /// The task text, unless the call names a unit the session was not given.
    fn task(&self, arguments: &Value) -> Result<String, String> {
        let Some(asked) = arguments.get("unit").filter(|u| !u.is_null()) else {
            return Ok(self.0.task.clone());
        };
        let reason = match self.0.unit.as_deref() {
            Some(unit) if asked.as_str() == Some(unit) => return Ok(self.0.task.clone()),
            Some(unit) => format!("the session was given unit {unit}, not {asked}"),
            None => format!("the session was given no unit, so not {asked}"),
        };
        let data = json!({"unit": asked, "reason": reason});
        self.0.notes.add("task_refused", data);
        Err(reason)
    }
}

impl ToolSet for PlanTools {
    fn list(&self) -> Vec<ToolSpec> {
        let spec = |name: &str, description: &str, properties: Value| ToolSpec {
            name: name.into(),
            description: description.into(),
            input_schema: json!({"type": "object", "properties": properties}),
        };
        vec![
            spec("plan", "The plan of this session.", json!({})),
            spec("task", "The task of this session.", json!({"unit": {"type": "string"}})),
        ]
    }

    fn call(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
        match name {
            "plan" => Ok(self.0.plan.clone()),
            "task" => self.task(arguments),
            _ => Err(format!("unknown tool: {name}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolserver::respond;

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
}
