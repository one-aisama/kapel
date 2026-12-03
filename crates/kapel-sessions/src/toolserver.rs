//! Kapel's tool server: answers one JSON-RPC message of a session from its tool sets (R-005, R-015).

use serde_json::{Value, json};

/// Name under which a session sees Kapel's tool server.
pub const TOOL_SERVER: &str = "kapel";

/// Description of one tool as a session sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

/// A group of tools served to a session.
pub trait ToolSet {
    /// The tools of this set.
    fn list(&self) -> Vec<ToolSpec>;
    /// Runs a listed tool; the error text is shown to the session.
    fn call(&mut self, name: &str, arguments: &Value) -> Result<String, String>;
}

/// Answers one JSON-RPC message; a message without an id is a notification.
pub fn respond(sets: &mut [Box<dyn ToolSet + Send>], message: &Value) -> Value {
    let Some(id) = message.get("id") else {
        return json!({"jsonrpc": "2.0", "result": {}});
    };
    let params = &message["params"];
    let result = match message["method"].as_str() {
        Some("initialize") => json!({
            "protocolVersion": params["protocolVersion"],
            "capabilities": {"tools": {}},
            "serverInfo": {"name": TOOL_SERVER, "version": env!("CARGO_PKG_VERSION")},
        }),
        Some("tools/list") => list(sets),
        Some("tools/call") => call(sets, params),
        _ => {
            let error = json!({"code": -32601, "message": "method not found"});
            return json!({"jsonrpc": "2.0", "id": id, "error": error});
        }
    };
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn list(sets: &[Box<dyn ToolSet + Send>]) -> Value {
    let tools: Vec<Value> = sets
        .iter()
        .flat_map(|set| set.list())
        .map(|t| json!({"name": t.name, "description": t.description, "inputSchema": t.input_schema}))
        .collect();
    json!({"tools": tools})
}

fn call(sets: &mut [Box<dyn ToolSet + Send>], params: &Value) -> Value {
    let name = params["name"].as_str().unwrap_or_default();
    let owner = sets.iter_mut().find(|set| set.list().iter().any(|t| t.name == name));
    let outcome = match owner {
        Some(set) => set.call(name, &params["arguments"]),
        None => Err(format!("unknown tool: {name}")),
    };
    match outcome {
        Ok(text) => json!({"content": [{"type": "text", "text": text}]}),
        Err(text) => json!({"content": [{"type": "text", "text": text}], "isError": true}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A set of the named tools; a call answers with its label, an argument `fail` makes it an error.
    struct Fake(&'static str, &'static [&'static str]);

    impl ToolSet for Fake {
        fn list(&self) -> Vec<ToolSpec> {
            let spec = |name: &&str| ToolSpec {
                name: (*name).into(),
                description: "d".into(),
                input_schema: json!({"type": "object"}),
            };
            self.1.iter().map(spec).collect()
        }

        fn call(&mut self, name: &str, arguments: &Value) -> Result<String, String> {
            let text = format!("{} {name}", self.0);
            if arguments["fail"] == true { Err(text) } else { Ok(text) }
        }
    }

    fn ask(method: &str, params: Value) -> Value {
        let mut sets: [Box<dyn ToolSet + Send>; 2] = [
            Box::new(Fake("one", &["plan"])),
            Box::new(Fake("two", &["task", "plan"])),
        ];
        respond(
            &mut sets,
            &json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params}),
        )
    }

    #[test]
    fn initialize_echoes_protocol_version() {
        let answer = ask("initialize", json!({"protocolVersion": "v-test"}));
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["result"]["protocolVersion"], "v-test");
        assert_eq!(answer["result"]["capabilities"], json!({"tools": {}}));
        assert_eq!(answer["result"]["serverInfo"]["name"], "kapel");
    }

    #[test]
    fn notification_gets_an_empty_result() {
        let answer = respond(&mut [], &json!({"method": "notifications/initialized"}));
        assert_eq!(answer, json!({"jsonrpc": "2.0", "result": {}}));
    }

    #[test]
    fn list_joins_all_sets_in_order() {
        let answer = ask("tools/list", json!({}));
        let tools = &answer["result"]["tools"];
        assert_eq!(tools[0]["name"], "plan");
        assert_eq!(tools[1]["name"], "task");
        assert_eq!(tools[2]["name"], "plan");
        assert_eq!(tools[0]["description"], "d");
        assert_eq!(tools[0]["inputSchema"], json!({"type": "object"}));
    }

    #[test]
    fn call_goes_to_the_first_set_listing_the_name() {
        let answer = ask("tools/call", json!({"name": "plan", "arguments": {}}));
        assert_eq!(
            answer["result"],
            json!({"content": [{"type": "text", "text": "one plan"}]})
        );
    }

    #[test]
    fn failed_call_is_marked_as_error() {
        let answer = ask("tools/call", json!({"name": "task", "arguments": {"fail": true}}));
        assert_eq!(answer["result"]["content"][0]["text"], "two task");
        assert_eq!(answer["result"]["isError"], true);
    }

    #[test]
    fn unknown_tool_is_an_error_result() {
        let answer = ask("tools/call", json!({"name": "absent"}));
        assert_eq!(answer["result"]["content"][0]["text"], "unknown tool: absent");
        assert_eq!(answer["result"]["isError"], true);
    }

    #[test]
    fn other_method_is_not_found() {
        let answer = ask("resources/list", json!({}));
        assert_eq!(answer["id"], 7);
        assert_eq!(answer["error"]["code"], -32601);
    }
}
