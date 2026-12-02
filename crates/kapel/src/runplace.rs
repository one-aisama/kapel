//! Placement of a waiting run on a device that fits, or the reason it waits (R-067, R-068, R-064).

use kapel_device::DeviceCard;
use kapel_device::fit::admits;
use kapel_device::waitreason::WaitReason;
use kapel_runs::device::{DeviceView, Placement, place};
use kapel_runs::list::{Run, RunList};
use kapel_runs::run::{Requirements, RunId};
use std::collections::BTreeMap;

/// Where a waiting run goes: a device name, or a wait with its reason and the need (for the owner).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Go(String),
    Wait(WaitReason, Requirements),
}

/// R-067, R-068: the device for the run, or why it waits. `place` has no `NoFit` to give
/// `wait_reason`, so Busy and NoDevice are mapped directly; they are the same two reasons.
pub fn decide(run: &Run, views: &[DeviceView], exclude: &[String], min_free_cpu: u8) -> Decision {
    match place(&run.requirements, views, min_free_cpu, exclude) {
        Placement::On(i) => Decision::Go(views[i].name.clone()),
        Placement::WaitBusy => Decision::Wait(WaitReason::Busy, run.requirements.clone()),
        Placement::NoSuitableDevice { need } => Decision::Wait(WaitReason::NoDevice, need),
    }
}

/// The first waiting run, in `order`, that can start; else the first waiting run with its wait.
/// A run sees only devices whose card admits its project (R-061); a view without a card is not seen.
pub fn first_to_start(
    list: &RunList,
    views: &[DeviceView],
    cards: &BTreeMap<String, DeviceCard>,
    order: &[RunId],
    min_free_cpu: u8,
) -> Option<(RunId, Decision)> {
    let mut first_wait = None;
    for &id in order {
        let Some(run) = list.runs().iter().find(|r| r.id == id) else {
            continue;
        };
        let seen: Vec<DeviceView> = views
            .iter()
            .filter(|v| cards.get(&v.name).is_some_and(|c| admits(c, &run.project.0)))
            .cloned()
            .collect();
        match decide(run, &seen, list.excluded_devices(id), min_free_cpu) {
            Decision::Go(name) => return Some((id, Decision::Go(name))),
            wait => first_wait = first_wait.or(Some((id, wait))),
        }
    }
    first_wait
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::parse_devices;
    use kapel_runs::run::{Os, ProjectId, RunKind};
    use std::collections::BTreeSet;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn view(name: &str, os: Os, free_cpu: u8) -> DeviceView {
        DeviceView {
            name: name.into(),
            os,
            programs: BTreeSet::new(),
            total_memory_mb: 8000,
            free_memory_mb: 8000,
            free_cpu_percent: free_cpu,
        }
    }

    fn cards(names: &[&str], project: &str) -> Result<BTreeMap<String, DeviceCard>, Box<dyn std::error::Error>> {
        let mut map = BTreeMap::new();
        for name in names {
            let text = format!(
                "[[device]]\nid = \"{name}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 8000\n\
                 env_version = \"0.1\"\nprojects = [\"{project}\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"c\"\n[device.programs]\n"
            );
            map.insert(
                (*name).to_owned(),
                parse_devices(&text).map_err(|e| format!("{e:?}"))?.remove(0),
            );
        }
        Ok(map)
    }

    fn queued(os: Option<Os>) -> RunList {
        let mut list = RunList::default();
        list.enqueue(Run {
            id: RunId(1),
            project: ProjectId("p".into()),
            kind: RunKind::Short,
            requirements: Requirements {
                os,
                ..Requirements::default()
            },
            enqueued_at: 1,
        });
        list
    }

    fn first(
        list: &RunList,
        views: &[DeviceView],
        names: &[&str],
        project: &str,
    ) -> Result<Option<Decision>, Box<dyn std::error::Error>> {
        let got = first_to_start(list, views, &cards(names, project)?, &[RunId(1)], 20);
        Ok(got.map(|(_, d)| d))
    }

    #[test]
    fn windows_run_waits_for_a_windows_device_then_goes() -> R {
        let list = queued(Some(Os::Windows));
        let linux = [view("lin", Os::Linux, 90)];
        let need = list.runs()[0].requirements.clone();
        assert_eq!(
            first(&list, &linux, &["lin"], "p")?,
            Some(Decision::Wait(WaitReason::NoDevice, need))
        );
        let both = [view("lin", Os::Linux, 90), view("win", Os::Windows, 90)];
        assert_eq!(
            first(&list, &both, &["lin", "win"], "p")?,
            Some(Decision::Go("win".into()))
        );
        Ok(())
    }

    #[test]
    fn busy_device_gives_busy() -> R {
        let list = queued(None);
        let got = first(&list, &[view("a", Os::Linux, 5)], &["a"], "p")?;
        assert!(matches!(got, Some(Decision::Wait(WaitReason::Busy, _))));
        Ok(())
    }

    #[test]
    fn excluded_device_is_used_only_when_alone() -> R {
        let mut list = queued(None);
        list.start(RunId(1), "a").map_err(|e| format!("{e:?}"))?;
        list.device_lost("a");
        let two = [view("a", Os::Linux, 90), view("b", Os::Linux, 90)];
        assert_eq!(first(&list, &two, &["a", "b"], "p")?, Some(Decision::Go("b".into())));
        assert_eq!(first(&list, &two[..1], &["a"], "p")?, Some(Decision::Go("a".into())));
        Ok(())
    }

    #[test]
    fn project_not_admitted_gets_no_device() -> R {
        let got = first(&queued(None), &[view("a", Os::Linux, 90)], &["a"], "other")?;
        assert!(matches!(got, Some(Decision::Wait(WaitReason::NoDevice, _))));
        Ok(())
    }
}
