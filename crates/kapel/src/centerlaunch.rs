//! The launch of a center session on this device (R-014, R-091, R-005, R-016).

use crate::claudeargs::claude_args;
use crate::host::{Host, Launching, Tag};
use crate::localos::local_os;
use crate::sessionnumbers::next_name;
use crate::sessiontask::Pin;
use crate::unitdirs;
use kapel_gate::reviewtask::ParentText;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_reqs::doc::Heading;
use kapel_sessions::workerinput::WorkerInput;
use kapel_sessions::{NewSession, Permissions, SessionRecord, StartItem, SystemRef, WorkerRequest};
use kapel_sessions::{center_rules, guard_main, start_center};
use kapel_wire::centercase::{Case, CaseKind};
use kapel_wire::centerfacts::case_prompt;
use kapel_wire::centerplan::with_cuts;
use std::path::PathBuf;
use std::sync::Arc;

/// What the launch of a center works with; `repo` and `units` are absolute.
pub struct CenterParts {
    pub repo: PathBuf,
    pub units: PathBuf,
    pub project: LocalProject,
    pub plan: PlanFile,
    pub requirements: String,
    pub claude: String,
    pub host: Arc<Host>,
    pub pin: Option<Pin>,
}

/// Starts a fresh center session about `case` on `connection`, in the folder of its unit when there is one,
/// else (always for an uncomposed case) in its own; `extra` follows the prompt of the case.
pub fn launch_center(
    parts: &CenterParts,
    events: &[Recorded],
    case: &Case,
    connection: Option<String>,
    extra: Option<&str>,
) -> Result<SessionRecord, String> {
    let project = &parts.project;
    let setting = project.roles.center.as_ref().unwrap_or(&project.roles.executor);
    let number = next_name(&format!("center-{}", case.seq), events);
    let mut folder = parts.units.join(&case.unit);
    let uncomposed = case.kind == CaseKind::Uncomposed;
    if uncomposed || !folder.is_dir() {
        folder = parts.units.join(&number);
        std::fs::create_dir_all(&folder).map_err(|e| format!("cannot make {}: {e}", folder.display()))?;
    }
    let shown = folder.to_string_lossy().into_owned();
    let parents = if uncomposed {
        item_parents(parts, events, &case.unit)
    } else {
        unitdirs::parent_texts(&parts.plan, &parts.requirements, &case.unit)
    };
    let mut prompt = case_prompt(events, &project.name, &parts.plan, case, &parents, &shown);
    if let Some(extra) = extra {
        prompt = format!("{prompt}\n{extra}");
    }
    let request = WorkerRequest {
        session: NewSession {
            device: "local".into(),
            folder: shown,
            role: Role::Center,
            model: setting.model.clone(),
            effort: setting.effort,
            permissions: Permissions::Default,
            started_by: None,
        },
        system: SystemRef {
            name: project.name.clone(),
            package_version: project.env_version.clone(),
        },
        number,
        inputs: vec![WorkerInput::Task],
        items: vec![StartItem::Rules],
    };
    let mut started =
        start_center(request, &project.name, &case.unit, prompt).map_err(|refused| refused.error.to_string())?;
    started.record.connection = connection;
    let launch = started.launch(local_os(), center_rules()).map_err(|e| e.to_string())?;
    let record = started.record;
    parts.host.launch(Launching {
        tag: Tag {
            record: record.clone(),
            unit: case.unit.clone(),
        },
        program: "sh".into(),
        args: claude_args(&record, &parts.claude, &folder, launch.args),
        hooks: launch.hooks,
        rule: guard_main(project.main_branch.clone(), launch.rule),
        prompt: started.prompt,
        pin: parts.pin.clone(),
        notes: Default::default(),
    })?;
    Ok(record)
}

/// The texts of the parent requirements of an item without units; a gap item is only in the journal.
fn item_parents(parts: &CenterParts, events: &[Recorded], item: &str) -> Vec<ParentText> {
    let view = with_cuts(&parts.plan, events, &parts.project.name);
    let blocks = kapel_reqs::doc::parse(&parts.requirements);
    let text_of = |id: &String| {
        let block = blocks.iter().find(
            |block| matches!(&block.heading, Heading::Requirement { number, .. } if format!("R-{number:03}") == *id),
        )?;
        let (id, text) = (id.clone(), block.text.clone());
        Some(ParentText { id, text })
    };
    let found = view.items.iter().filter(|entry| entry.id == item);
    found.flat_map(|entry| &entry.parent).filter_map(text_of).collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const PROJECT: &str = r#"
name = "demo"
plan = "plan.toml"
requirements = "requirements.md"
main_branch = "main"
units_folder = "units"
required_systems = ["linux"]
env_version = "3"
roles.executor = { model = "model-a", effort = "medium" }
roles.reviewer = { model = "model-b", effort = "high" }
"#;

    /// A temp folder that is removed when dropped, also when an assert fails.
    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_center_starts_in_the_unit_folder_with_its_role_or_the_executors() -> Result<(), Box<dyn std::error::Error>> {
        let dir = Dir(std::env::temp_dir().join(format!("kapel-centerlaunch-{}", std::process::id())));
        let folder = dir.0.join("units").join("U-1");
        std::fs::create_dir_all(&folder)?;
        let claude = dir.0.join("claude");
        let script = r#"#!/bin/sh
{ pwd; printf '%s\n' "$@"; } > "$0.part" && mv "$0.part" "$0.seen"
cat > /dev/null
"#;
        // A child writes the script: no handle of this process can keep it busy when it is run.
        let write = r#"printf '%s' "$1" > "$2" && chmod +x "$2""#;
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", write, "sh", script]).arg(&claude);
        assert!(sh.status()?.success());
        let mut parts = CenterParts {
            repo: dir.0.join("repo"),
            units: dir.0.join("units"),
            project: kapel_project::localproject::parse_project(PROJECT)?,
            plan: kapel_plan::parse_plan("wave = 1").map_err(|e| format!("{e:?}"))?,
            requirements: String::new(),
            claude: claude.to_string_lossy().into_owned(),
            host: Arc::new(Host::new()?),
            pin: None,
        };
        let case = Case {
            unit: "U-1".into(),
            kind: CaseKind::Stuck,
            seq: 4,
        };
        let record = launch_center(&parts, &[], &case, None, None)?;
        assert_eq!((record.model.as_str(), record.role), ("model-a", Role::Center));
        let seen_file = dir.0.join("claude.seen");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::remove_file(&seen_file)?;
        let center = "model = \"model-c\"\neffort = \"low\"";
        let text = format!("{PROJECT}[roles.center]\n{center}\n");
        parts.project = kapel_project::localproject::parse_project(&text)?;
        let record = launch_center(&parts, &[], &case, None, None)?;
        assert!(record.number.starts_with("center-4"), "{}", record.number);
        assert_eq!(record.role, Role::Center);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !seen_file.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let seen = std::fs::read_to_string(&seen_file)?;
        let lines: Vec<&str> = seen.lines().collect();
        assert_eq!(lines.first().map(PathBuf::from), Some(folder));
        assert!(lines.windows(2).any(|pair| pair == ["--model", "model-c"]), "{seen}");
        Ok(())
    }
}
