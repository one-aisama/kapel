//! The prompt of the session that writes a system (R-011, R-136, R-005).

use kapel_env::class::{Class, Element, ElementKind, Topic};
use kapel_env::package::{Package, Version};
use kapel_model::Role;
use kapel_system::content::{ActionKind, Hook, Moment, Part};
use kapel_system::system::System;

/// The file of the session folder that holds the whole system.
pub(crate) const FILE: &str = "system.json";

/// The first prompt of the session; `change` says the file already holds the system to edit.
/// It ends with an example of the shape of the file.
pub fn system_prompt(change: bool, instruction: &str) -> Result<String, String> {
    let task = if change {
        "Change the system in the existing file: edit that file and keep the name."
    } else {
        "Create a new system."
    };
    let example = serde_json::to_string_pretty(&example()).map_err(|e| e.to_string())?;
    Ok(format!(
        "{instruction}\n\n{task}\n\
         Write the whole system as JSON to {FILE} in the session folder and end the turn.\n\
         Guards and checks cannot be removed; security ones change only by the owner's word.\n\
         A counter body is TOML: threshold, action, event (the journal event kind it counts), \
         window_days (0 is the whole journal) and an optional filter of event data keys to string values.\n\
         An example of the shape:\n{example}"
    ))
}

/// A small system that shows every shape the file can hold.
fn example() -> System {
    let part = |id: &str| Part {
        id: id.into(),
        description: "what it is".into(),
        location: "where it is stored".into(),
        body: "its text".into(),
        roles: vec![Role::Center, Role::Executor],
    };
    System {
        name: "example".into(),
        logic: "how the work goes".into(),
        steps: vec![part("step")],
        rules: vec![part("rule")],
        utilities: vec![part("utility")],
        hooks: vec![Hook {
            part: part("hook"),
            moment: Moment::AfterAction,
            action: ActionKind::ChangeFile,
            enabled: true,
            class: Class::Quality,
            topic: Topic::Other,
        }],
        watchers: vec![part("watcher")],
        counters: vec![Part {
            body: "threshold = 3\naction = \"what to do at the threshold\"\n\
                   event = \"journal event kind\"\nwindow_days = 7\n[filter]\nkey = \"value\""
                .into(),
            ..part("counter")
        }],
        plan_template: "the template of a plan".into(),
        package: Package {
            version: Version(1),
            elements: vec![Element {
                id: "guard".into(),
                kind: ElementKind::Guard,
                class: Class::Security,
                topic: Topic::Secrets,
                enabled: true,
                text: "no secrets".into(),
            }],
            docs: Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_holds_the_instruction_the_file_and_a_valid_example() -> Result<(), Box<dyn std::error::Error>> {
        for change in [false, true] {
            let prompt = system_prompt(change, "test first")?;
            assert!(prompt.starts_with("test first") && prompt.contains(FILE), "{prompt}");
            assert_eq!(prompt.contains("keep the name"), change);
            let (_, shape) = prompt.split_once("An example of the shape:\n").ok_or("no example")?;
            let system: System = serde_json::from_str(shape)?;
            assert_eq!(system.validate(), Ok(()));
            assert!(shape.contains("\"roles\""), "{shape}");
        }
        Ok(())
    }

    #[test]
    fn the_example_counter_has_a_threshold_and_an_action() -> Result<(), Box<dyn std::error::Error>> {
        let system = example();
        let counter = system.counters.first().ok_or("no counter")?;
        let body = kapel_system::counterbody::parse(&counter.id, &counter.body)?;
        assert!(body.counter.threshold() > 0);
        assert!(!body.counter.action().trim().is_empty());
        Ok(())
    }
}
