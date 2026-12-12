//! What the kinds of the description tell about a project: a user interface and the networked fact (R-157, R-158).

use std::path::Path;

use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_sessions::NewEvent;
use kapel_wire::declaredfacts::{NETWORKED, USER_INTERFACE, fact_event, recorded_fact};
use toml_edit::{DocumentMut, Item};

const NETWORKED_KINDS: [&str; 3] = ["web", "api", "database"];

/// Marks a user interface in the project file and gives the facts to journal. A recorded fact is never replaced, so
/// the owner's switch wins.
pub(crate) fn keep_traits(
    repo: &Path,
    events: &[Recorded],
    project: &str,
    role: Role,
    kinds: &[String],
) -> Result<Vec<NewEvent>, String> {
    let interface = keep_user_interface(repo, kinds.iter().any(|kind| kind == "ui"))?;
    let networked = kinds.iter().any(|kind| NETWORKED_KINDS.contains(&kind.as_str()));
    let facts = [(USER_INTERFACE, interface), (NETWORKED, networked)];
    Ok(facts
        .into_iter()
        .filter(|(fact, holds)| *holds && recorded_fact(events, project, fact).is_none())
        .map(|(fact, value)| journaled(fact_event(project, role, fact, value)))
        .collect())
}

/// Whether the project has a user interface; `shown` writes it into the project file, which never turns it off.
fn keep_user_interface(repo: &Path, shown: bool) -> Result<bool, String> {
    let path = repo.join(".kapel/project.toml");
    let named = |error: String| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(|error| named(error.to_string()))?;
    let mut document = text.parse::<DocumentMut>().map_err(|error| named(error.to_string()))?;
    if document.get(USER_INTERFACE).and_then(Item::as_bool) == Some(true) {
        return Ok(true);
    }
    if shown {
        document.insert(USER_INTERFACE, toml_edit::value(true));
        std::fs::write(&path, document.to_string()).map_err(|error| named(error.to_string()))?;
    }
    Ok(shown)
}

fn journaled(event: Event) -> NewEvent {
    NewEvent {
        kind: event.kind,
        project: event.project,
        who: event.who,
        device: String::new(),
        package_version: event.package_version,
        data: event.data.unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projectfiles::read_local;
    use crate::stepnotes::step_note;
    use crate::wire_register::register_event;
    use crate::wire_steps::tests::{Dir, who};
    use crate::wire_steps::{StepEnv, record_step_journaled};
    use kapel_core::core::Core;
    use kapel_env::declared::Value;
    use kapel_journal::Who;
    use kapel_project::card::ProjectKind;
    use kapel_project::steplog::step_event;
    use kapel_project::systemuse::given_out_event;
    use kapel_project::template::Step;
    use kapel_system::shipped::DEFAULT_SYSTEM;
    use kapel_wire::declaredfacts::record_networked;
    use kapel_wire::declaredvalue::effective_settings;
    use kapel_wire::projectlife::switch_project_system;
    use kapel_wire::systemchecks::system_checks_when;

    type Outcome = Result<(), Box<dyn std::error::Error>>;

    fn env() -> StepEnv {
        StepEnv {
            claude: "claude".into(),
            limiter: Default::default(),
            review_timeout: std::time::Duration::from_secs(10),
        }
    }

    /// A project on the default system whose Description step, with these kinds, is recorded with its facts.
    fn described(tag: &str, kinds: &str, owner_says: Option<bool>) -> Result<(Dir, Core), Box<dyn std::error::Error>> {
        let dir = Dir::new(tag)?;
        let description = dir.0.join(".kapel/template/description.toml");
        let text = std::fs::read_to_string(&description)?;
        std::fs::write(&description, format!("{text}\nkinds = {kinds}"))?;
        let mut core = Core::open(&dir.0.join("core.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let owner = Who {
            role: Role::Owner,
            ..who()
        };
        let (_, event) =
            register_event(core.events_after(0), "demo", ProjectKind::New, owner.clone())?.ok_or("registered twice")?;
        core.record(event)?;
        switch_project_system(&mut core, "demo", owner, DEFAULT_SYSTEM)?;
        if let Some(value) = owner_says {
            record_networked(&mut core, "demo", Role::Owner, value)?;
        }
        let (mut journal, mut missing) = (Vec::new(), Vec::new());
        let to = (&mut journal, &mut missing);
        let event = record_step_journaled(&dir.0, core.events_after(0), who(), Step::Description, &env(), to)?;
        for new in journal {
            core.record(new.into_event(0))?;
        }
        core.record(event)?;
        Ok((dir, core))
    }

    fn value(core: &Core, name: &str) -> Result<Value, Box<dyn std::error::Error>> {
        let all = effective_settings(core.events_after(0), "demo")?;
        let found = all.into_iter().find(|e| e.setting.declaration.name == name);
        Ok(found.ok_or("no setting")?.setting.current)
    }

    fn levels(core: &Core) -> Result<[Value; 2], Box<dyn std::error::Error>> {
        Ok([value(core, "asvs_level")?, value(core, "personal_data")?])
    }

    fn texts(values: [&str; 2]) -> [Value; 2] {
        values.map(|text| Value::Text(text.into()))
    }

    fn skeleton_note(core: &mut Core) -> Result<String, Box<dyn std::error::Error>> {
        for step in Step::all()
            .into_iter()
            .skip(1)
            .take_while(|step| *step != Step::Skeleton)
        {
            core.record(step_event("demo", step, who()))?;
        }
        Ok(step_note("demo", core.events_after(0)))
    }

    #[test]
    fn a_user_interface_switches_on_the_gate_check_and_the_skeleton_note() -> Outcome {
        let (dir, mut core) = described("traits-ui", "['ui']", None)?;
        assert!(read_local(&dir.0)?.1.user_interface);
        assert_eq!(recorded_fact(core.events_after(0), "demo", NETWORKED), None);
        assert!(skeleton_note(&mut core)?.contains("`accessibility_command`"));
        let record = given_out_event("demo", "U-1", core.events_after(0)).ok_or("no record")?;
        core.record(record)?;
        let interface = read_local(&dir.0)?.1.user_interface;
        let flag = |key: &str| key == USER_INTERFACE && interface;
        let checks = system_checks_when("demo", "U-1", core.events_after(0), &flag)?;
        assert!(checks.iter().any(|check| check.id == "check-ui_accessibility"));
        Ok(())
    }

    #[test]
    fn a_served_or_storing_project_is_recorded_as_networked() -> Outcome {
        for kind in NETWORKED_KINDS {
            let (dir, mut core) = described(&format!("traits-{kind}"), &format!("['{kind}']"), None)?;
            assert_eq!(recorded_fact(core.events_after(0), "demo", NETWORKED), Some(true));
            assert_eq!(levels(&core)?, texts(["1", "on"]), "{kind}");
            assert!(!read_local(&dir.0)?.1.user_interface);
            assert!(!skeleton_note(&mut core)?.contains("accessibility_command"));
        }
        Ok(())
    }

    #[test]
    fn the_owners_no_recorded_before_stays() -> Outcome {
        let (_dir, core) = described("traits-owner", "['web']", Some(false))?;
        assert_eq!(recorded_fact(core.events_after(0), "demo", NETWORKED), Some(false));
        assert_eq!(levels(&core)?, texts(["none", "none"]));
        Ok(())
    }

    #[test]
    fn a_project_with_no_kinds_changes_nothing() -> Outcome {
        let (dir, core) = described("traits-none", "[]", None)?;
        for fact in [NETWORKED, USER_INTERFACE] {
            assert_eq!(recorded_fact(core.events_after(0), "demo", fact), None);
        }
        let file = std::fs::read_to_string(dir.0.join(".kapel/project.toml"))?;
        assert!(!file.contains(USER_INTERFACE), "{file}");
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_skeleton_step_of_a_user_interface_is_red_without_the_command_and_green_with_it() -> Outcome {
        use crate::wire_skeleton::tests::commit_skeleton;
        use crate::wire_steps::record_step;
        use crate::wire_steps::tests::skeleton_dir;
        let cases = [
            ("", true),
            ("user_interface = true", false),
            ("user_interface = true\naccessibility_command = 'true'", true),
        ];
        for (index, (keys, green)) in cases.into_iter().enumerate() {
            let elements = crate::defaultsystem::elements()
                .into_iter()
                .filter(|e| e.id == "ui_accessibility" || e.id == "check-ui_accessibility_declared")
                .collect();
            let (dir, events) = skeleton_dir(&format!("traits-skeleton-{index}"), ProjectKind::New, elements)?;
            let path = dir.0.join(".kapel/project.toml");
            let text = std::fs::read_to_string(&path)?;
            std::fs::write(&path, format!("{text}\n{keys}\n"))?;
            commit_skeleton(&dir.0, ["true", "true", "true"])?;
            let error = record_step(&dir.0, &events, who(), Step::Skeleton, &env()).err();
            assert_eq!(error.is_none(), green, "{keys}: {error:?}");
        }
        Ok(())
    }
}
