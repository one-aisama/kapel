//! The center's mark on a proposed edit; the program applies the small-edit fork to it (R-051).

use crate::base::draft_in;
use crate::centerapply::{ApplyError, check_folder};
use crate::plan::record_plan_change;
use crate::settingslog::settings_from_events;
use kapel_core::core::Core;
use kapel_gate::fork::{EditFacts, ForkDecision, SmallEditLimits, small_fork};
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::PlanFile;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// What the center says about a proposed edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mark {
    pub small: bool,
    pub title: String,
    pub what: String,
    pub files: Vec<String>,
    pub size: u32,
    pub check: String,
}

/// Applies the mark to the open proposal `id`: a unit or a return to the project, and the center's decision that
/// closes the proposal, in one batch. A proposal that the center decided or gave up on is refused. `plan` is the view that holds the origin unit of the proposal.
pub fn apply_mark(
    core: &mut Core,
    project: &str,
    session: &str,
    plan: &PlanFile,
    id: &str,
    mark: &Mark,
) -> Result<ForkDecision, ApplyError> {
    core.batch(|core| {
        let refused = |why: &str| ApplyError::Refused(format!("proposal {id}: {why}"));
        let ours = || {
            let events = core.events_after(0).iter().map(Recorded::event);
            events.filter(|e| e.project == project)
        };
        let proposal = ours()
            .find(|e| e.kind == "edit_proposed" && e.data.as_ref().is_some_and(|d| d["id"] == id))
            .ok_or_else(|| refused("no such proposal"))?;
        let seq = proposal.seq;
        let closes = |kind: &str| matches!(kind, "center_decision" | "center_gave_up");
        if ours().any(|e| closes(&e.kind) && e.cause == Some(seq)) {
            return Err(refused("already closed"));
        }
        if !mark.check.trim().is_empty() {
            crate::checkcmd::startable_in(&mark.check, check_folder(core, project).as_deref())
                .map_err(|why| refused(&why))?;
        }
        let settings = settings_from_events(core.events_after(0), project);
        let settings = settings.map_err(|e| ApplyError::Failed(e.to_string()))?;
        let mut limits = SmallEditLimits::default();
        if let Some(lines) = settings.get("small_edit_lines") {
            limits.max_lines = u32::try_from(lines).unwrap_or(u32::MAX);
        }
        let facts = EditFacts {
            from_spec: false,
            marked_small_obvious: mark.small,
            lines: mark.size,
            files_edited: u32::try_from(mark.files.len()).unwrap_or(u32::MAX),
            has_check: !mark.check.trim().is_empty(),
        };
        let decision = small_fork(&facts, &limits);
        match &decision {
            ForkDecision::RunningAtOnce => {
                let origin = proposal.data.as_ref().and_then(|d| d["origin_unit"].as_str());
                let unit = plan.units.iter().find(|u| Some(u.id.as_str()) == origin);
                let unit = unit.ok_or_else(|| refused("the origin unit is not in the plan"))?;
                let data = json!({"id": id, "item": unit.item, "title": mark.title, "what": mark.what,
                    "files": mark.files, "size": mark.size, "check": mark.check});
                core.record(draft_in(project, "edit_unit_added", Role::Program, Some(id), data))?;
                let item = std::slice::from_ref(&unit.item);
                let from = std::slice::from_ref(&unit.id);
                let why = "a small obvious edit";
                record_plan_change(core, project, "added", id, item, Role::Center, why, from)
                    .map_err(|e| ApplyError::Failed(format!("{e:?}")))?;
            }
            ForkDecision::ToProject { reason } => {
                let data = json!({"id": id, "reason": reason});
                core.record(draft_in(project, "edit_to_project", Role::Program, Some(id), data))?;
            }
            ForkDecision::NotApplicable => return Err(refused("the fork does not apply")),
        }
        let data = json!({"case": "edit", "outcome": "edit", "mark": mark});
        let mut closing = draft_in(project, "center_decision", Role::Center, Some(id), data);
        closing.who.session = Some(session.to_string());
        closing.cause = Some(seq);
        core.record(closing)?;
        Ok(decision)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::centerapply::give_up;
    use crate::centercase::open_cases;
    use crate::findings::record_findings;
    use crate::settingslog::change_setting;
    use crate::testdir::TestDir;
    use kapel_env::class::{Class, Element, ElementKind, Topic};
    use kapel_env::package::{Package, Version};
    use kapel_journal::Who;
    use kapel_metrics::settings::Settings;
    use kapel_model::Role;
    use kapel_plan::parse_plan;
    use kapel_project::card::ProjectKind;
    use kapel_project::projectfolders::{DeviceFolder, ProjectFolders, folders_event};
    use kapel_project::registry::{register_next, registration_event};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const PLAN: &str = "wave=1\n[[unit]]\nid='U-1'\nitem='P'\ntitle='t'\nfiles=[]\nsize=1\nwhat='w'\n";

    /// A journal with the open proposal U-1-F1 of a review of U-1, and the plan view that holds U-1.
    fn journal(name: &str) -> R<(TestDir, Core, PlanFile)> {
        let dir = TestDir::new("editfork", name)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        record_findings(&mut core, "web", "U-1", "abc", "FINDING: a.rs | 9 | fix | test")?;
        Ok((dir, core, parse_plan(PLAN).map_err(|e| format!("{e:?}"))?))
    }

    fn mark(size: u32, files: &[&str], check: &str) -> Mark {
        Mark {
            small: true,
            title: "t".to_string(),
            what: "w".to_string(),
            files: files.iter().map(|f| f.to_string()).collect(),
            size,
            check: check.to_string(),
        }
    }

    #[test]
    fn a_big_edit_two_files_no_check_or_no_mark_go_to_the_project_once() -> R {
        let unmarked = Mark {
            small: false,
            ..mark(1, &["a.rs"], "cargo test")
        };
        let rows = [
            ("lines", mark(31, &["a.rs"], "cargo test"), "more lines"),
            ("files", mark(30, &["a.rs", "b.rs"], "cargo test"), "one file"),
            ("check", mark(30, &["a.rs"], " "), "no check"),
            ("mark", unmarked, "not marked"),
        ];
        for (name, mark, why) in rows {
            let (_dir, mut core, plan) = journal(name)?;
            let got = apply_mark(&mut core, "web", "s-1", &plan, "U-1-F1", &mark);
            assert!(matches!(&got, Ok(ForkDecision::ToProject { reason }) if reason.contains(why)));
            let new: Vec<_> = core.events_after(0).iter().skip(2).map(Recorded::event).collect();
            let kinds: Vec<&str> = new.iter().map(|e| e.kind.as_str()).collect();
            assert_eq!(kinds, ["edit_to_project", "center_decision"]);
            let data = new[0].data.clone().ok_or("no data")?;
            assert!(data["reason"].as_str().is_some_and(|r| r.contains(why)));
            assert_eq!(new[1].unit.as_deref(), Some("U-1-F1"));
            assert_eq!(new[1].cause, Some(core.events_after(0)[1].event().seq));
            let again = apply_mark(&mut core, "web", "s-1", &plan, "U-1-F1", &mark);
            assert!(matches!(&again, Err(ApplyError::Refused(r)) if r.contains("already")));
            assert_eq!(core.events_after(0).len(), 4);
        }
        Ok(())
    }

    #[test]
    fn thirty_lines_one_file_and_a_check_make_a_unit_once() -> R {
        let (_dir, mut core, plan) = journal("unit")?;
        let thirty = mark(30, &["a.rs"], "cargo test");
        let got = apply_mark(&mut core, "web", "s-1", &plan, "U-1-F1", &thirty);
        assert_eq!(got, Ok(ForkDecision::RunningAtOnce));
        let new: Vec<_> = core.events_after(0).iter().skip(2).map(Recorded::event).collect();
        let kinds: Vec<&str> = new.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["edit_unit_added", "plan_change", "center_decision"]);
        let unit = json!({"id": "U-1-F1", "item": "P", "title": "t", "what": "w", "files": ["a.rs"],
            "size": 30, "check": "cargo test"});
        assert_eq!(new[0].data, Some(unit));
        let change = new[1].data.clone().ok_or("no data")?;
        assert_eq!(change["change"], json!("added"));
        assert_eq!(
            (&change["parent"], &change["affects"]),
            (&json!(["P"]), &json!(["U-1"]))
        );
        assert_eq!((new[1].who.role, new[2].who.role), (Role::Center, Role::Center));
        assert_eq!(new[2].cause, Some(core.events_after(0)[1].event().seq));
        let again = apply_mark(&mut core, "web", "s-1", &plan, "U-1-F1", &thirty);
        assert!(matches!(&again, Err(ApplyError::Refused(r)) if r.contains("already")));
        assert_eq!(core.events_after(0).len(), 5);
        Ok(())
    }

    #[test]
    fn a_prose_check_is_refused_and_the_proposal_stays_open_but_a_command_makes_the_unit() -> R {
        let (_dir, mut core, plan) = journal("prose")?;
        let prose = mark(9, &["a.rs"], "the tests pass");
        let got = apply_mark(&mut core, "web", "s-1", &plan, "U-1-F1", &prose);
        assert!(matches!(&got, Err(ApplyError::Refused(r)) if r.starts_with("proposal U-1-F1:")));
        assert_eq!(core.events_after(0).len(), 2);
        let command = mark(9, &["a.rs"], "cargo test -p x");
        let got = apply_mark(&mut core, "web", "s-1", &plan, "U-1-F1", &command);
        assert_eq!(got, Ok(ForkDecision::RunningAtOnce));
        Ok(())
    }

    #[test]
    fn a_relative_check_is_looked_up_in_the_project_folder() -> R {
        let who = Who {
            role: Role::Owner,
            session: None,
            env: None,
            model: None,
        };
        let command = mark(9, &["a.rs"], "./run_tests.sh");
        for (name, exists) in [("absent", false), ("present", true)] {
            let (dir, mut core, plan) = journal(name)?;
            let folder = dir.join("project");
            std::fs::create_dir_all(&folder)?;
            if exists {
                std::fs::write(folder.join("run_tests.sh"), "#!/bin/sh\n")?;
                #[cfg(unix)]
                std::fs::set_permissions(
                    folder.join("run_tests.sh"),
                    std::os::unix::fs::PermissionsExt::from_mode(0o755),
                )?;
            }
            let element = Element {
                id: "a".into(),
                kind: ElementKind::Guard,
                class: Class::Quality,
                topic: Topic::Other,
                enabled: true,
                text: "x".into(),
            };
            let package = Package {
                version: Version(1),
                elements: vec![element],
                docs: vec![],
            };
            let reg = register_next(&[], "web", ProjectKind::Existing, &package).map_err(|e| format!("{e:?}"))?;
            core.record(registration_event(&reg, who.clone())?)?;
            let primary = DeviceFolder {
                device: "local".into(),
                folder: folder.to_string_lossy().into_owned(),
            };
            let folders = ProjectFolders {
                primary,
                others: vec![],
            };
            core.record(folders_event("web", who.clone(), &folders).map_err(|e| format!("{e:?}"))?)?;
            let got = apply_mark(&mut core, "web", "s-1", &plan, "U-1-F1", &command);
            if exists {
                assert_eq!(got, Ok(ForkDecision::RunningAtOnce));
            } else {
                assert!(
                    matches!(&got, Err(ApplyError::Refused(r)) if r.contains("no such file in the project")),
                    "{got:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn a_given_up_proposal_is_closed_for_the_fork() -> R {
        let (dir, mut core, plan) = journal("gave-up")?;
        let open = open_cases(core.events_after(0), "web", &plan);
        let case = open.iter().find(|c| c.unit == "U-1-F1").ok_or("no open case")?;
        give_up(&mut core, "web", "s-1", case, "no answer")?;
        drop(core);
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let before = core.events_after(0).len();
        let got = apply_mark(
            &mut core,
            "web",
            "s-1",
            &plan,
            "U-1-F1",
            &mark(30, &["a.rs"], "cargo test"),
        );
        assert!(matches!(&got, Err(ApplyError::Refused(r)) if r.contains("already")));
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn the_journaled_setting_moves_the_line_limit_and_an_unknown_id_is_refused() -> R {
        let (_dir, mut core, plan) = journal("small")?;
        let mut settings = Settings::default();
        change_setting(&mut core, &mut settings, "web", "small_edit_lines", 31, "owner", "w", 1)?;
        let got = apply_mark(
            &mut core,
            "web",
            "s-1",
            &plan,
            "U-1-F1",
            &mark(31, &["a.rs"], "cargo test"),
        );
        assert_eq!(got, Ok(ForkDecision::RunningAtOnce));
        let unknown = apply_mark(
            &mut core,
            "web",
            "s-1",
            &plan,
            "U-1-F9",
            &mark(1, &["a.rs"], "cargo test"),
        );
        assert!(matches!(&unknown, Err(ApplyError::Refused(r)) if r.contains("no such")));
        Ok(())
    }
}
