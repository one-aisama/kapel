//! The owner's remark about the product: it is recorded verbatim and becomes a plan item (R-033).

use crate::backend::registered;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_journal::{Event, Recorded};
use kapel_link::Done;
use kapel_merge::version::Version;
use kapel_model::Role;
use kapel_plan::PlanFile;
use kapel_reqs::remark::{Parent, Remark};
use kapel_wire::owneritems::{OwnerItem, OwnerItemError, record_owner_item};
use serde_json::json;

const REMARKED: &str = "owner_remark";
const TITLE_CHARS: usize = 80;

fn refused(why: String) -> Refusal {
    Refusal::Refused(why)
}

/// Records the owner's remark and its plan item in one batch; the item's parent is the named version,
/// else the remark. `plan` is the plan of the project. A refusal records nothing.
pub fn remark(
    core: &mut Core,
    plan: &PlanFile,
    project: &str,
    version: Option<&str>,
    text: &str,
) -> Result<Done, Refusal> {
    let title = text.trim().lines().next();
    let title = title.ok_or_else(|| refused("a remark needs a text".to_string()))?;
    let title: String = title.chars().take(TITLE_CHARS).collect();
    let events = core.events_after(0);
    if !registered(events, project) {
        return Err(refused(format!("no project {project}")));
    }
    let version = version.map(str::parse::<Version>).transpose();
    let version = version.map_err(|e| refused(e.to_string()))?;
    let all = events.iter().map(Recorded::event);
    let earlier = all.filter(|e| e.kind == REMARKED && e.project == project);
    let id = (earlier.count() + 1).to_string();
    let data = json!({"id": id, "text": text, "version": version.map(|v| v.to_string())});
    let event = json!({"seq": 0, "kind": REMARKED, "project": project, "who": {"role": "owner"}, "data": data});
    let event: Event = serde_json::from_value(event).map_err(|e| Refusal::Unavailable(e.to_string()))?;
    let remarks = [Remark {
        id: id.clone(),
        text: text.to_string(),
    }];
    let base = format!("remark-{id}");
    let new = OwnerItem {
        base: &base,
        title: &title,
        view: true,
        parent: version.map_or(Parent::Remark(&id), Parent::Version),
        remarks: &remarks,
    };
    let done = core.batch(|core| {
        core.record(event)?;
        record_owner_item(core, plan, project, new, Role::Program)
    });
    done.map_err(|e| match e {
        OwnerItemError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => refused(other.to_string()),
    })?;
    let seq = core.events_after(0).last().map(|r| r.event().seq);
    Ok(Done { seq })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::pages::Pages;
    use kapel_link::{Action, Page, Query};
    use kapel_plan::parse_plan;
    use kapel_reqs::remark::{Refusal as Kept, check_reject_without_parent};
    use kapel_wire::centerplan::with_cuts;
    use kapel_wire::planjournal::record_plan_file;
    use kapel_wire::versions::publish_version;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// A temp folder that is removed on drop.
    struct TestDir(std::path::PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn a_remark_for_an_unregistered_project_is_refused_by_name() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-remark-unknown-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let action = Action::Remark {
            project: "nope".into(),
            version: None,
            text: "broke".into(),
        };
        let before = core.events_after(0).len();
        let answer = Backend::new(NoLive).act(&mut core, &action);
        assert!(
            matches!(&answer, Err(Refusal::Refused(why)) if why.contains("nope")),
            "{answer:?}"
        );
        assert_eq!(core.events_after(0).len(), before);
        Ok(())
    }

    #[test]
    fn a_remark_becomes_a_kept_plan_item_and_refusals_record_nothing() -> R {
        let dir = TestDir(std::env::temp_dir().join(format!("kapel-pages-remark-{}", std::process::id())));
        std::fs::create_dir_all(&dir.0)?;
        let mut core = Core::open(&dir.0.join("j.jsonl"))?;
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        let data = json!({"card": card, "package": {"version": 1, "elements": [], "docs": []}});
        let registration = json!({"seq": 0, "kind": "project_registered", "project": "p",
            "who": {"role": "program"}, "data": data});
        core.record(serde_json::from_value(registration)?)?;
        let version = publish_version(&mut core, "p", "aaa", &[])?.to_string();
        let plan = parse_plan("wave=2\n").map_err(|e| format!("{e:?}"))?;
        let before = core.events_after(0).len();
        for (project, version, text) in [
            ("p", None, " \n "),
            ("q", None, "broke"),
            ("p", Some("9.9.9"), "broke"),
            ("p", Some("new"), "broke"),
        ] {
            let answer = remark(&mut core, &plan, project, version, text);
            assert!(matches!(answer, Err(Refusal::Refused(_))), "{answer:?}");
        }
        let unknown = remark(&mut core, &plan, "p", Some("9.9.9"), "broke");
        assert!(
            matches!(&unknown, Err(Refusal::Refused(why)) if why == "there is no such version"),
            "{unknown:?}"
        );
        let bad = remark(&mut core, &plan, "p", Some("new"), "broke");
        let words = "A version is three numbers separated by dots, without leading zeros.";
        assert!(matches!(&bad, Err(Refusal::Refused(why)) if why == words), "{bad:?}");
        assert_eq!(core.events_after(0).len(), before);
        // Without a live plan the action works on the plan rebuilt from the journal.
        record_plan_file(&mut core, "p", &plan)?;
        let before = core.events_after(0).len();
        let mut backend = Backend::new(NoLive);
        let long = "x".repeat(90);
        for (named, text) in [(None, "broke\nin detail"), (Some(version.as_str()), long.as_str())] {
            let action = Action::Remark {
                project: "p".into(),
                version: named.map(Into::into),
                text: text.into(),
            };
            backend.act(&mut core, &action).map_err(|e| format!("{e:?}"))?;
        }
        let added: Vec<_> = core.events_after(0)[before..].iter().map(|r| r.event()).collect();
        let kinds: Vec<_> = added.iter().map(|e| (e.kind.as_str(), e.who.role)).collect();
        let pair = [("owner_remark", Role::Owner), ("plan_change", Role::Program)];
        assert_eq!(kinds, [pair, pair].concat());
        let first = json!({"id": "1", "text": "broke\nin detail", "version": null});
        assert_eq!(added[0].data, Some(first));
        let second = json!({"id": "2", "text": long, "version": version});
        assert_eq!(added[2].data, Some(second));
        let items = with_cuts(&plan, core.events_after(0), "p").items;
        let seen: Vec<_> = items
            .iter()
            .map(|i| (i.id.as_str(), i.title.as_str(), i.parent.concat(), i.wave, i.view))
            .collect();
        let want = [
            ("remark-1", "broke", "remark:1".to_string(), 2, true),
            ("remark-2", &long[..80], format!("version:{version}"), 2, true),
        ];
        assert_eq!(seen, want);
        for item in &items {
            assert_eq!(check_reject_without_parent(item), Err(Kept::RemarkItem));
        }
        let query = Query::ProjectStructure { project: "p".into() };
        let page = backend.page_at(&core, &query, 0);
        let Ok(Page::ProjectStructure(structure)) = page else {
            return Err(format!("{page:?}").into());
        };
        let parts: Vec<_> = structure.parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(parts, ["broke", &long[..80]]);
        Ok(())
    }
}
