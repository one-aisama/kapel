//! What the creation session is told about the current template step and its evidence (R-023, R-109).

use crate::asvsgaps::security_level_note;
use kapel_journal::Recorded;
use kapel_project::steplog;
use kapel_project::template::Step;
use kapel_wire::centerfacts::programs_note;
use kapel_wire::checkcmd::device_programs;
use kapel_wire::confirmgate::added_existing;
use kapel_wire::declaredfacts::{USER_INTERFACE, recorded_fact};
use kapel_wire::reqtopics::uncovered_topics;

/// How the evidence of the Description step is written, with an example of its fields.
const DESCRIPTION_EVIDENCE: &str = r#"
Write its evidence to the file .kapel/template/description.toml with the fields task (the task in brief), goal, in_scope and out_of_scope (what is in and what is not), scenarios (each with text and check), constraints, unclear (each with mark, question and 2 or 3 options; an empty list when nothing is unclear), and kinds (the kinds of the project that pick its code rules, from ui, database, api, web; an empty list for a small tool; the owner sees them in the journal). An example of the format, not of the content:
```toml
task = "a todo list"
goal = "track tasks"
in_scope = ["adding tasks"]
out_of_scope = ["sharing"]
scenarios = [{ text = "add a task", check = "the task is listed" }]
constraints = ["works offline"]
unclear = [{ mark = "storage", question = "Where are tasks kept?", options = ["a file", "a database"] }]
kinds = ["ui"]
```"#;

const PRINCIPLES_EVIDENCE: &str = "
Write its evidence to the file .kapel/template/principles.toml with the only key principles, a list of strings \
(the project's principles on quality and checks).";

const REQUIREMENTS_EVIDENCE: &str = "
Write its evidence to the project's requirements file docs/requirements.md. Each requirement has this form, \
the numbers growing; an example of the format, not of the content:
```markdown
### R-001 Title
- What: a task is added
- Check: test: add a task and list it
- Source: the description
- Origin: derived
```
What the owner told about how the product works or looks gets `Origin: owner's view`, and you ask the owner \
to confirm each such record; everything else is `Origin: derived`.";

/// How the evidence of the View confirmation step is written.
const RETELLING_EVIDENCE: &str = "
Write its evidence to the file .kapel/template/retelling.toml with the fields number (a new one for each new version) \
and text (your retelling of the view to the owner). \
After the owner answered a retelling, first write every answer into docs/requirements.md (a record the owner told \
gets `Origin: owner's view`); do not ask the owner about them one by one: the yes on the next retelling confirms them. \
Then write the new retelling version that shows the changed texts. A point still to settle is given in retelling.toml \
as one `[[open]]` table with `question` and exactly two `options`, one point per version.";

const BASE_VERSION_EVIDENCE: &str = "
It has no file: a reviewer session reads the requirements. If it refuses them, fix the requirements.";

const STACK_EVIDENCE: &str = r#"
Write its evidence to the file .kapel/template/stack.toml with the fields context, options (2 or 3, each with name and comparison), recommended (a position in options, from 0), consequences and decision.
Before the owner speaks, write your recommendation and the options, and leave decision as `{ owner = { option = 0 } }` (option is your recommended one). Do not choose for the owner. The program passes the step only after the owner's word is in the journal. Use `{ pick_it_yourself = { option = 0 } }` only when the owner told you to pick. An example of the format, not of the content:
```toml
context = "a command line tool"
options = [{ name = "Rust", comparison = "fast" }, { name = "Go", comparison = "simple" }]
recommended = 0
consequences = "longer builds"
decision = { owner = { option = 0 } }
```"#;

/// The Stack text of an existing project the program added: the repository's own stack, a yes or no (R-111).
const EXISTING_STACK_EVIDENCE: &str = "
The repository already exists. Write the evidence file .kapel/template/stack.toml with the fields context, \
options, recommended, consequences and decision. options holds one option (name and comparison): the stack \
the repository already uses. recommended is 0 and decision is `{ owner = { option = 0 } }`. The owner answers \
yes or no. The program passes the step only after the owner's word is in the journal.";

const STRUCTURE_EVIDENCE: &str = "
Write its evidence to the file .kapel/template/structure.toml with the tables system_in_environment and major_parts, \
each with text (the diagram) and baseline (the baseline number of the requirements; the template's first one is 1).
Before the structure file, write the key `sensitive_paths` into .kapel/project.toml: the relative files, or folders \
ending in a slash, whose change needs the closest checks; an empty list when there are none.";

const SKELETON_EVIDENCE: &str = "
Write the project skeleton and its evidence, the file .kapel/template/skeleton.toml with the keys build, linter, \
tests (a command each) and timeout (seconds). The commands run in a sandbox on a fresh clone of the main branch. \
The commands run offline: declared dependencies are installed beforehand by the program and are on PATH \
(python is that environment). Never create a venv, never run pip, uv, npm install or npm ci. \
Write the key `languages` into .kapel/project.toml: the languages of the chosen stack in lower case \
(rust, python, typescript). \
A Python project writes its manifest pyproject.toml (the step refuses without it). \
Third-party dependencies, the test runner included, are declared in the project's own list \
(Python: pyproject.toml or requirements*.txt; TypeScript: package.json, devDependencies included). The gate installs \
prebuilt packages from that list without package build scripts, and nothing else is installed. \
The placeholder test checks only that the program's package can be imported or its version or help printed, \
never the exit code or output of a run without arguments or any other behaviour. Its file is named with \
`skeleton` (for example tests/test_skeleton.py). The unit that builds the real behaviour deletes the \
placeholder test file and adds real tests.";

const ACCESSIBILITY_EVIDENCE: &str = "
The project has a user interface: write the key `accessibility_command` into .kapel/project.toml, a command that \
checks the interface after WCAG 2.2. Its tool is declared in the project's own dependency list and it runs offline.";

/// The Skeleton text of an existing project the program added: its own commands, no new files (R-111).
const EXISTING_SKELETON_EVIDENCE: &str = "
The repository already exists. Name its real build, linter and test commands in the evidence file \
.kapel/template/skeleton.toml with the keys build, linter, tests (a command each) and timeout (seconds). \
The commands run in a sandbox on a fresh clone of the main branch. \
The commands run offline: declared dependencies are installed beforehand by the program and are on PATH \
(python is that environment). Never create a venv, never run pip, uv, npm install or npm ci. \
Write the key `languages` into .kapel/project.toml: the languages of the repository in lower case \
(rust, python, typescript). Write no manifest, no stand-in test and no other project file. \
The step does not require a Python manifest: do not write one and do not ask the owner for one.";

const PLAN_EVIDENCE: &str = r#"
Write its evidence to the file plan/plan.toml with items and units. Every item names at least one existing requirement as parent. Every unit has a non-empty files list and a check command, and its size (estimated lines of code and tests) is at most 100, the largest the plan allows. Every requirement whose Check is a test has a plan item. When the scenarios name commands the product is run with, one unit wires them into the project's entry point (replacing the skeleton's placeholder entry point) and lists in deps every unit whose code it calls. When an item has several units, give each unit its requirements list: every test-checked parent of the item is named by at least one unit. A check is a command the core runs, never a sentence. Units without a dependency between them are built at the same time, each in its own branch that does not hold the others' code; a unit that imports, calls, runs or tests what another unit writes, a check of the whole test suite included, names that unit in deps. Each unit has kind (fix, feature or breaking) and, when users see the change, change (its line in the list of changes) and change_group (added, changed, deprecated, removed, fixed or security). An example of the format, not of the content:
```toml
wave = 1
[[item]]
id = "P-001"
title = "Task list"
parent = ["R-001"]
wave = 1
[[unit]]
id = "U-001"
item = "P-001"
title = "Add a task"
what = "a task is added to the list"
files = ["src/tasks.rs"]
size = 60
check = "cargo test"
kind = "feature"
change = "Tasks can be added"
change_group = "added"
[[unit]]
id = "U-002"
item = "P-001"
title = "List the tasks"
what = "the added tasks are listed"
deps = ["U-001"]
files = ["src/list.rs"]
size = 40
check = "cargo test"
kind = "feature"
change = "Tasks can be listed"
change_group = "added"
```"#;

/// The Plan sentences of a new project that an added existing project is not told.
const NEW_PLAN_SENTENCES: &str = "Every requirement whose Check is a test has a plan item. \
When the scenarios name commands the product is run with, one unit wires them into the project's entry point \
(replacing the skeleton's placeholder entry point) and lists in deps every unit whose code it calls.";

/// What an added existing project is told in their place (R-111, R-113).
const EXISTING_PLAN_SENTENCES: &str = "A requirement needs no plan item only when an entry of .kapel/recovered.toml names it in its field \
`requirement`; an equal number links nothing. \
There is no placeholder entry point to replace. The first plan item touches at most one part of the project. \
A part is the first folder of a path, or the folder under crates, packages, apps, services, libs, modules or src; \
the files at the repository root are one part, and tests, documents, plan/, .kapel/ and manifests do not count.";

/// What an added existing project is told beyond the Principles evidence (R-113).
const EXISTING_PRINCIPLES_SENTENCE: &str = " Principles are only rules that cannot be seen in the code, \
never an overview of the project.";

pub(crate) const NO_REPORT: &str =
    "Do not report to the owner that a step or a review passed: the program tells that from its own records.";

/// The common text: how the session works without a shell.
const NO_SHELL: &str = "
This session has no shell (no Bash) by design and that is not a blocker: it only writes files in the project folder. \
The program commits them, runs the checks, records each passed step and sends the next step; \
steps that need the owner's word appear in Notifications.";

const OWNER_QUESTIONS: &str = "
Ask the owner every question, a licence or any other doubt, with the AskUserQuestion tool with 2 to 4 answer options; \
a question written only in chat text is never seen by the owner.";

/// How the evidence of `step` is written.
fn evidence(step: Step) -> &'static str {
    match step {
        Step::Description => DESCRIPTION_EVIDENCE,
        Step::Principles => PRINCIPLES_EVIDENCE,
        Step::Requirements => REQUIREMENTS_EVIDENCE,
        Step::ViewConfirmation => RETELLING_EVIDENCE,
        Step::BaseVersion => BASE_VERSION_EVIDENCE,
        Step::Stack => STACK_EVIDENCE,
        Step::Structure => STRUCTURE_EVIDENCE,
        Step::Skeleton => SKELETON_EVIDENCE,
        Step::Plan => PLAN_EVIDENCE,
    }
}

/// The quality topics the requirements check demands and how to skip one; empty with none or on an error.
fn topics_note(project: &str, events: &[Recorded]) -> String {
    match uncovered_topics(events, project, "") {
        Ok(topics) if !topics.is_empty() => format!(
            "\nThe check demands these quality topics: {}. To skip one, write a line outside the requirement \
             blocks: `Not relevant: <topic>: <reason>`. Do not invent a requirement for a topic that does not \
             matter to the project.",
            topics.join(", ")
        ),
        _ => String::new(),
    }
}

/// The current template step of the project and how its evidence is written; empty with no step left.
pub(crate) fn step_note(project: &str, events: &[Recorded]) -> String {
    let Some(step) = steplog::progress(project, events).next() else {
        return String::new();
    };
    let security = if step == Step::Principles {
        security_level_note(project, events)
    } else {
        String::new()
    };
    let topics = if step == Step::Requirements {
        topics_note(project, events)
    } else {
        String::new()
    };
    let programs = if matches!(step, Step::Plan | Step::Skeleton) {
        programs_note(&device_programs())
    } else {
        String::new()
    };
    let text = match step {
        Step::Principles if added_existing(project, events) => {
            format!("{}{EXISTING_PRINCIPLES_SENTENCE}", evidence(step))
        }
        Step::Stack if added_existing(project, events) => EXISTING_STACK_EVIDENCE.into(),
        Step::Skeleton if added_existing(project, events) => EXISTING_SKELETON_EVIDENCE.into(),
        Step::Plan if added_existing(project, events) => {
            evidence(step).replace(NEW_PLAN_SENTENCES, EXISTING_PLAN_SENTENCES)
        }
        _ => evidence(step).to_string(),
    };
    let interface = step == Step::Skeleton && recorded_fact(events, project, USER_INTERFACE) == Some(true);
    let accessibility = if interface { ACCESSIBILITY_EVIDENCE } else { "" };
    format!(
        "\nThe current template step is \"{}\". Its check: {}{}{accessibility}{programs}{security}{topics}{NO_SHELL}\n\
         Mark unclear points and ask the owner about them, never guess. The program checks the files, \
         and only the owner's word confirms the retelling: you record neither. {NO_REPORT}{OWNER_QUESTIONS}",
        step.label(),
        step.check_text(),
        text,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_project::card::ProjectKind;
    use kapel_project::stack::StackRecord;

    fn example(step: Step) -> Result<&'static str, &'static str> {
        let rest = evidence(step).split("```toml\n").nth(1);
        rest.and_then(|rest| rest.split("```").next()).ok_or("no example")
    }

    #[test]
    fn every_step_has_evidence_text_and_the_stack_and_plan_examples_parse() -> Result<(), Box<dyn std::error::Error>> {
        for step in Step::all() {
            assert!(!evidence(step).trim().is_empty(), "{step:?}");
        }
        let stack: StackRecord = toml::from_str(example(Step::Stack)?)?;
        assert_eq!(stack.problems(), []);
        let plan = kapel_plan::parse_plan(example(Step::Plan)?).map_err(|error| format!("{error:?}"))?;
        assert_eq!((plan.items.len(), plan.units.len()), (1, 2));
        for unit in &plan.units {
            kapel_wire::checkcmd::startable(&unit.check)?;
            assert_eq!(unit.kind, Some(kapel_plan::ChangeKind::Feature));
            assert!(unit.change.is_some());
            assert_eq!(unit.change_group, Some(kapel_plan::ChangeGroup::Added));
        }
        Ok(())
    }

    #[test]
    fn every_step_note_says_to_ask_with_the_question_tool() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = demo("questions")?;
        for step in Step::all() {
            let note = step_note("demo", core.events_after(0));
            for words in [
                "every question, a licence or any other doubt",
                "AskUserQuestion tool with 2 to 4 answer options",
                "written only in chat text is never seen by the owner",
            ] {
                assert!(note.contains(words), "{step:?}: {words}");
            }
            core.record(steplog::step_event("demo", step, owner()))?;
        }
        Ok(())
    }

    #[test]
    fn the_retelling_note_says_to_write_the_answers_before_the_next_retelling() {
        let note = evidence(Step::ViewConfirmation);
        for word in [
            "every answer",
            "owner's view",
            "[[open]]",
            "question",
            "exactly two `options`",
            "one point per version",
        ] {
            assert!(note.contains(word), "{word}");
        }
    }

    #[test]
    fn the_description_note_names_the_kinds_and_says_the_owner_sees_them() {
        let note = evidence(Step::Description);
        assert!(note.contains("kinds") && note.contains("owner sees them"));
    }

    #[test]
    fn the_stack_note_says_what_the_session_writes_before_the_owner_speaks() {
        let note = evidence(Step::Stack);
        for word in [
            "recommendation",
            "options",
            "owner = { option",
            "only after the owner's word is in the journal",
        ] {
            assert!(note.contains(word), "{word}");
        }
    }

    #[test]
    fn the_requirements_note_tells_the_two_origins_and_asks_to_confirm_the_view() {
        let note = evidence(Step::Requirements);
        for words in [
            "`Origin: owner's view`",
            "confirm each such record",
            "else is `Origin: derived`",
        ] {
            assert!(note.contains(words), "{words}");
        }
    }

    #[test]
    fn the_structure_note_asks_for_the_sensitive_paths_first() {
        let note = evidence(Step::Structure);
        for words in [
            "Before the structure file",
            "`sensitive_paths`",
            ".kapel/project.toml",
            "empty list",
        ] {
            assert!(note.contains(words), "{words}");
        }
    }

    #[test]
    fn the_skeleton_note_asks_for_the_languages_and_no_gate_steps() {
        let note = evidence(Step::Skeleton);
        assert!(note.contains("`languages`") && note.contains("(rust, python, typescript)"));
        assert!(!note.contains("[[gate]]"));
    }

    #[test]
    fn the_skeleton_note_asks_for_the_manifest_and_a_placeholder_of_the_start_only() {
        let note = evidence(Step::Skeleton);
        for words in [
            "manifest pyproject.toml (the step refuses without it)",
            "package can be imported or its version or help printed",
            "never the exit code or output of a run without arguments or any other behaviour",
            "deletes the placeholder test file and adds real tests",
        ] {
            assert!(note.contains(words), "{words}");
        }
    }

    #[test]
    fn the_skeleton_note_says_where_dependencies_are_declared() {
        let note = evidence(Step::Skeleton);
        for words in [
            "the test runner included, are declared in the project's own list",
            "Python: pyproject.toml or requirements*.txt",
            "TypeScript: package.json, devDependencies included",
            "prebuilt packages from that list without package build scripts",
            "nothing else is installed",
        ] {
            assert!(note.contains(words), "{words}");
        }
    }

    #[test]
    fn the_plan_note_names_the_change_fields() {
        let note = evidence(Step::Plan);
        for words in [
            "fix, feature or breaking",
            "when users see the change",
            "deprecated, removed, fixed or security",
        ] {
            assert!(note.contains(words), "{words}");
        }
    }

    #[test]
    fn the_plan_note_asks_for_tested_requirements_and_a_unit_that_wires_the_commands() {
        let note = evidence(Step::Plan);
        for words in [
            "Every requirement whose Check is a test has a plan item",
            "When an item has several units, give each unit its requirements list",
            "scenarios name commands the product is run with, one unit wires them",
            "replacing the skeleton's placeholder entry point",
            "lists in deps every unit whose code it calls",
        ] {
            assert!(note.contains(words), "{words}");
        }
    }

    #[test]
    fn the_plan_note_names_the_size_limit_and_what_every_unit_and_item_has() {
        let note = evidence(Step::Plan);
        let limit = kapel_plan::Settings::default().unit_size_limit;
        assert!(note.contains(&format!("is at most {limit}, the largest the plan allows")));
        for words in [
            "Every item names at least one existing requirement as parent",
            "Every unit has a non-empty files list and a check command",
        ] {
            assert!(note.contains(words), "{words}");
        }
    }

    /// A new project "demo" on the default system, in a journal of its own.
    fn demo(name: &str) -> Result<(crate::testdir::TestDir, kapel_core::core::Core), Box<dyn std::error::Error>> {
        use crate::testdir::TestDir;
        use kapel_core::core::Core;
        use kapel_project::card::ProjectKind;
        use kapel_wire::projectlife::switch_project_system;
        let dir = TestDir::new("stepnotes", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        crate::firststart::prepare(&mut core)?;
        let (_, event) = crate::wire_register::register_event(core.events_after(0), "demo", ProjectKind::New, owner())?
            .ok_or("registered twice")?;
        core.record(event)?;
        switch_project_system(&mut core, "demo", owner(), "default").map_err(|e| format!("{e:?}"))?;
        Ok((dir, core))
    }

    fn owner() -> kapel_journal::Who {
        kapel_journal::Who {
            role: kapel_model::Role::Owner,
            session: None,
            env: None,
            model: None,
        }
    }

    /// The security section for a project on the default system, with the networked fact and the override as given.
    fn section(networked: bool, level: Option<&str>) -> Result<String, Box<dyn std::error::Error>> {
        use kapel_env::change::Actor;
        use kapel_env::declared::Value;
        use kapel_model::Role;
        use kapel_wire::declaredfacts::record_networked;
        use kapel_wire::declaredlog::override_setting;
        use kapel_wire::declaredvalue::effective_settings;
        let (_dir, mut core) = demo("security")?;
        record_networked(&mut core, "demo", Role::Owner, networked)?;
        if let Some(level) = level {
            let all = effective_settings(core.events_after(0), "demo")?;
            let settings: Vec<_> = all.into_iter().map(|e| e.setting).collect();
            let value = Value::Text(level.into());
            let owner_word = Actor::owner_word("J-1").ok_or("blank")?;
            override_setting(&mut core, "demo", &settings, "asvs_level", value, &owner_word, "test")?;
        }
        Ok(security_level_note("demo", core.events_after(0)))
    }

    #[test]
    fn the_requirements_note_names_the_topics_and_how_to_skip_one() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = demo("topics")?;
        for step in [Step::Description, Step::Principles] {
            core.record(steplog::step_event("demo", step, owner()))?;
        }
        let topics = uncovered_topics(core.events_after(0), "demo", "")?;
        let first = topics.first().ok_or("the default system has no topics")?;
        let note = step_note("demo", core.events_after(0));
        assert!(note.contains(first.as_str()) && note.contains("Not relevant: <topic>: <reason>"));
        Ok(())
    }

    #[test]
    fn the_plan_and_skeleton_notes_name_the_programs_of_the_device() -> Result<(), Box<dyn std::error::Error>> {
        let (_dir, mut core) = demo("programs")?;
        let want = programs_note(&device_programs());
        assert!(want.contains("programs on this device: "));
        for step in Step::all() {
            let note = step_note("demo", core.events_after(0));
            let named = matches!(step, Step::Plan | Step::Skeleton);
            assert_eq!(note.contains(&want), named, "{step:?}");
            core.record(steplog::step_event("demo", step, owner()))?;
        }
        Ok(())
    }

    #[test]
    fn only_the_skeleton_note_of_a_new_project_asks_for_a_manifest_and_a_placeholder()
    -> Result<(), Box<dyn std::error::Error>> {
        for (name, kind) in [("new", ProjectKind::New), ("existing", ProjectKind::Existing)] {
            let (_dir, mut core) = demo(name)?;
            if kind == ProjectKind::Existing {
                add_existing(&mut core)?;
            }
            let project = if kind == ProjectKind::New { "demo" } else { "old" };
            for step in Step::all().into_iter().take_while(|step| *step != Step::Skeleton) {
                core.record(steplog::step_event(project, step, owner()))?;
            }
            let note = step_note(project, core.events_after(0));
            assert!(note.contains("skeleton.toml"), "{note}");
            let new = kind == ProjectKind::New;
            assert_eq!(
                note.contains("manifest pyproject.toml (the step refuses without it)"),
                new
            );
            assert_eq!(note.contains("placeholder"), new, "{note}");
        }
        Ok(())
    }

    #[test]
    fn only_the_plan_note_of_an_existing_project_leaves_out_tested_requirements_and_the_entry_point()
    -> Result<(), Box<dyn std::error::Error>> {
        for (project, kind) in [("demo", ProjectKind::New), ("old", ProjectKind::Existing)] {
            let (_dir, mut core) = demo(&format!("plan-{project}"))?;
            if kind == ProjectKind::Existing {
                add_existing(&mut core)?;
            }
            for step in Step::all().into_iter().take_while(|step| *step != Step::Plan) {
                core.record(steplog::step_event(project, step, owner()))?;
            }
            let note = step_note(project, core.events_after(0));
            let new = kind == ProjectKind::New;
            assert_eq!(note.contains(evidence(Step::Plan)), new, "{note}");
            assert_eq!(note.contains("whose Check is a test"), new, "{note}");
            assert_eq!(note.contains("replacing the skeleton's placeholder"), new, "{note}");
            for words in [
                "only when an entry of .kapel/recovered.toml names it",
                "no placeholder entry point to replace",
                "first plan item touches at most one part of the project",
            ] {
                assert_eq!(note.contains(words), !new, "{words}");
            }
        }
        Ok(())
    }

    #[test]
    fn only_the_stack_note_of_an_existing_project_asks_for_the_repositorys_own_stack()
    -> Result<(), Box<dyn std::error::Error>> {
        for (project, kind) in [("demo", ProjectKind::New), ("old", ProjectKind::Existing)] {
            let (_dir, mut core) = demo(&format!("stack-{project}"))?;
            if kind == ProjectKind::Existing {
                add_existing(&mut core)?;
            }
            for step in Step::all().into_iter().take_while(|step| *step != Step::Stack) {
                core.record(steplog::step_event(project, step, owner()))?;
            }
            let note = step_note(project, core.events_after(0));
            let new = kind == ProjectKind::New;
            assert_eq!(note.contains(evidence(Step::Stack)), new, "{note}");
            for words in [".kapel/template/stack.toml", "`{ owner = { option = 0 } }`"] {
                assert!(note.contains(words), "{words}");
            }
            for words in [
                "holds one option",
                "the stack the repository already uses",
                "recommended is 0",
                "The owner answers yes or no",
            ] {
                assert_eq!(note.contains(words), !new, "{words}");
            }
        }
        Ok(())
    }

    #[test]
    fn only_the_skeleton_note_of_an_existing_project_asks_for_no_manifest() -> Result<(), Box<dyn std::error::Error>> {
        for (project, kind) in [("demo", ProjectKind::New), ("old", ProjectKind::Existing)] {
            let (_dir, mut core) = demo(&format!("skeleton-{project}"))?;
            if kind == ProjectKind::Existing {
                add_existing(&mut core)?;
            }
            for step in Step::all().into_iter().take_while(|step| *step != Step::Skeleton) {
                core.record(steplog::step_event(project, step, owner()))?;
            }
            let note = step_note(project, core.events_after(0));
            let new = kind == ProjectKind::New;
            assert_eq!(note.contains("the step refuses without it"), new, "{note}");
            assert!(!note.contains("counts as the Python manifest"), "{note}");
            for words in [
                "does not require a Python manifest",
                "do not write one and do not ask the owner for one",
            ] {
                assert_eq!(note.contains(words), !new, "{words}");
            }
        }
        Ok(())
    }

    /// Adds the existing project "old" the way the program does.
    fn add_existing(core: &mut kapel_core::core::Core) -> Result<(), Box<dyn std::error::Error>> {
        let created =
            serde_json::json!({"seq": 0, "kind": "project_created", "project": "old", "who": {"role": "owner"}});
        core.record(serde_json::from_value(created)?)?;
        let kind = ProjectKind::Existing;
        let (_, event) = crate::wire_register::register_event(core.events_after(0), "old", kind, owner())?
            .ok_or("registered twice")?;
        core.record(event)?;
        Ok(())
    }

    #[test]
    fn the_principles_note_tells_the_level_and_its_requirements() -> Result<(), Box<dyn std::error::Error>> {
        let networked = section(true, None)?;
        assert!(
            networked.contains("application security level: 1\n") && networked.contains("held: V1.2.4 by sec-sql\n")
        );
        let local = section(false, None)?;
        assert!(
            local.contains("application security level: none\n")
                && !local.contains("held:")
                && !local.contains("open in ")
        );
        assert!(section(true, Some("2"))?.contains("application security level: 2\n"));
        Ok(())
    }
}
