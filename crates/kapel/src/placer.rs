//! The pick of the device of a new line: the desk offers, the harness picks (R-063, R-064, R-067, R-115).

use kapel_device::fit::admits;
use kapel_device::{DeviceCard, Os};
use kapel_journal::Recorded;
use kapel_metrics::kind;
use kapel_runs::device::{DeviceView, Fit, fit};
use kapel_runs::run::{Os as RunOs, Requirements};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What the desk offers: the devices, their cards and running runs, the devices each unit avoids and the
/// devices that get no line.
#[derive(Default)]
pub struct Offer {
    pub views: Vec<DeviceView>,
    pub cards: BTreeMap<String, DeviceCard>,
    pub running: BTreeMap<String, usize>,
    /// R-067: how many runs at once each device takes; an absent device has no limit.
    pub places: BTreeMap<String, u32>,
    pub avoid: BTreeMap<String, Vec<String>>,
    pub min_free_cpu: u8,
    /// R-083: the devices whose package check does not pass.
    pub blocked: BTreeSet<String>,
}

impl Offer {
    /// R-067: whether the running runs of the device are fewer than its places.
    fn has_place(&self, name: &str) -> bool {
        let running = self.running.get(name).copied().unwrap_or(0);
        self.places.get(name).is_none_or(|&places| running < places as usize)
    }

    /// R-067: the suiting devices that have a free place.
    fn fitting<'a>(&'a self, project: &'a str, needs: &'a Requirements) -> impl Iterator<Item = &'a String> {
        self.suiting(project, needs).filter(|name| self.has_place(name))
    }

    /// R-067, R-083: the devices that are not blocked, admit the project and have what the run needs and free
    /// processor, whether or not a place is free.
    fn suiting<'a>(&'a self, project: &'a str, needs: &'a Requirements) -> impl Iterator<Item = &'a String> {
        let views = self.views.iter().filter(move |view| {
            !self.blocked.contains(&view.name)
                && self.cards.get(&view.name).is_some_and(|card| admits(card, project))
                && fit(needs, view, self.min_free_cpu) == Fit::Fits
        });
        views.map(|view| &view.name)
    }

    /// R-064, R-115: the fitting devices that the unit does not avoid.
    fn fitting_unit<'a>(
        &'a self,
        project: &'a str,
        unit: &str,
        needs: &'a Requirements,
    ) -> impl Iterator<Item = &'a String> {
        let avoid = self.avoid.get(unit);
        let fitting = self.fitting(project, needs);
        fitting.filter(move |name| !avoid.is_some_and(|devices| devices.contains(name)))
    }
}

/// The latest offer, shared between the desk and the harness.
#[derive(Clone, Default)]
pub struct Placer(Arc<Mutex<Offer>>);

impl Placer {
    pub(crate) fn offer(&self) -> MutexGuard<'_, Offer> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the offer with the desk's latest one.
    pub fn publish(&self, offer: Offer) {
        *self.offer() = offer;
    }

    /// R-063, R-067, R-115: the fitting device with the fewest runs, never one the unit avoids.
    pub fn pick(&self, project: &str, unit: &str, needs: &Requirements) -> Result<String, String> {
        let mut offer = self.offer();
        let free = offer.fitting_unit(project, unit, needs);
        let best = free.min_by_key(|&name| (offer.running.get(name).copied().unwrap_or(0), name));
        let Some(name) = best.cloned() else {
            return Err(format!("no device can take the line of unit {unit} of {project}"));
        };
        *offer.running.entry(name.clone()).or_default() += 1;
        Ok(name)
    }

    /// R-064, R-067, R-115: whether some device would fit the unit's run if nothing was avoided and a place was
    /// free, but none fits now.
    pub fn must_hold(&self, project: &str, unit: &str, needs: &Requirements) -> bool {
        let offer = self.offer();
        offer.suiting(project, needs).next().is_some() && offer.fitting_unit(project, unit, needs).next().is_none()
    }

    /// R-067, R-068: whether some device of the offer fits such a run of the project, whatever its unit avoids.
    pub fn can_take(&self, project: &str, needs: &Requirements) -> bool {
        self.offer().fitting(project, needs).next().is_some()
    }
}

/// R-067, R-068: whether the only device of a harness can never take such a run; its load is not asked.
/// An unknown fact is passed as one that satisfies the needs.
pub(crate) fn lacks(needs: &Requirements, name: &str, os: Os, programs: BTreeSet<String>, memory_mb: u64) -> bool {
    let view = DeviceView {
        name: name.to_owned(),
        os: match os {
            Os::Linux => RunOs::Linux,
            Os::Windows => RunOs::Windows,
            Os::Macos => RunOs::Macos,
        },
        programs,
        total_memory_mb: memory_mb,
        free_memory_mb: memory_mb,
        free_cpu_percent: 100,
    };
    fit(needs, &view, 0) == Fit::Lacks
}

/// R-064, R-115: per unit of the project the devices that returned its runs and were not confirmed since.
pub fn avoided(events: &[Recorded], project: &str) -> BTreeMap<String, Vec<String>> {
    let mut units: BTreeMap<u64, &str> = BTreeMap::new();
    let mut avoid: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for event in events.iter().map(Recorded::event) {
        match event.kind.as_str() {
            kind::RUN_QUEUED if event.project == project => {
                let run = event.run.as_deref().and_then(|r| r.parse().ok());
                if let (Some(run), Some(unit)) = (run, event.unit.as_deref()) {
                    units.insert(run, unit);
                }
            }
            kind::RUN_RETURNED => {
                let run = event.data.as_ref().and_then(|d| d.get("run")).and_then(Value::as_u64);
                let unit = run.and_then(|r| units.get(&r));
                let (Some(unit), Some(device)) = (unit, event.device.as_ref()) else {
                    continue;
                };
                let devices = avoid.entry((*unit).to_owned()).or_default();
                if !devices.contains(device) {
                    devices.push(device.clone());
                }
            }
            "device_confirmed" => {
                for devices in avoid.values_mut() {
                    devices.retain(|d| Some(d) != event.device.as_ref());
                }
                avoid.retain(|_, devices| !devices.is_empty());
            }
            _ => {}
        }
    }
    avoid
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_core::core::Core;
    use kapel_device::{DeviceId, parse_devices};
    use kapel_runs::run::{Os, RunId};
    use kapel_wire::device::device_event;
    use kapel_wire::runevents::record_run_queued;
    use serde_json::json;

    type R = Result<(), Box<dyn std::error::Error>>;

    /// Idle devices, all admitting the project `p`.
    fn offer(names: &[&str]) -> Result<Offer, Box<dyn std::error::Error>> {
        let mut offer = Offer::default();
        for name in names {
            let text = format!(
                "[[device]]\nid = \"{name}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
                 env_version = \"1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
                 [device.processor]\ncores = 2\nmodel = \"x\"\n[device.programs]\n"
            );
            let card = parse_devices(&text).map_err(|e| e.to_string())?.remove(0);
            offer.cards.insert((*name).to_owned(), card);
            offer.views.push(DeviceView {
                name: (*name).to_owned(),
                os: Os::Linux,
                programs: Default::default(),
                total_memory_mb: 1024,
                free_memory_mb: 1024,
                free_cpu_percent: 80,
            });
        }
        Ok(offer)
    }

    #[test]
    fn only_an_admitting_device_with_free_processor_takes_a_line() -> R {
        let placer = Placer::default();
        assert!(!placer.can_take("p", &Requirements::default()));
        let mut busy = offer(&["a", "b"])?;
        busy.min_free_cpu = 10;
        busy.views[0].free_cpu_percent = 5;
        placer.publish(busy);
        assert_eq!(placer.pick("p", "U-1", &Requirements::default())?, "b");
        assert!(placer.can_take("p", &Requirements::default()) && !placer.can_take("other", &Requirements::default()));
        let refused = placer
            .pick("other", "U-1", &Requirements::default())
            .err()
            .ok_or("picked")?;
        assert!(refused.contains("no device can take the line"));
        let mut full = offer(&["a"])?;
        full.min_free_cpu = 90;
        placer.publish(full);
        assert!(
            !placer.can_take("p", &Requirements::default())
                && placer.pick("p", "U-1", &Requirements::default()).is_err()
        );
        Ok(())
    }

    #[test]
    fn a_poisoned_lock_is_taken_over() -> R {
        let placer = Placer::default();
        let other = placer.clone();
        let broken = std::thread::spawn(move || {
            let _held = other.offer();
            std::panic::resume_unwind(Box::new("poison"));
        });
        assert!(broken.join().is_err() && placer.0.is_poisoned());
        placer.publish(offer(&["a"])?);
        assert!(placer.can_take("p", &Requirements::default()));
        assert_eq!(placer.pick("p", "U-1", &Requirements::default())?, "a");
        Ok(())
    }

    #[test]
    fn only_a_device_with_what_the_run_needs_is_picked_and_a_blocked_one_never() -> R {
        let placer = Placer::default();
        let windows = Requirements {
            os: Some(Os::Windows),
            ..Requirements::default()
        };
        placer.publish(offer(&["a", "b"])?);
        assert!(!placer.can_take("p", &windows));
        let refused = placer.pick("p", "U-1", &windows).err().ok_or("picked")?;
        assert!(refused.contains("no device can take the line"));
        let mut mixed = offer(&["a", "w"])?;
        mixed.views[1].os = Os::Windows;
        mixed.running.insert("w".to_owned(), 5);
        placer.publish(mixed);
        assert!(placer.can_take("p", &windows));
        assert_eq!(placer.pick("p", "U-1", &windows)?, "w");
        let named = Requirements {
            device: Some("b".to_owned()),
            ..Requirements::default()
        };
        let mut pool = offer(&["a", "b"])?;
        pool.running.insert("b".to_owned(), 5);
        placer.publish(pool);
        assert_eq!(placer.pick("p", "U-1", &named)?, "b");
        let mut blocked = offer(&["a", "b"])?;
        blocked.blocked.insert("b".to_owned());
        placer.publish(blocked);
        assert!(!placer.can_take("p", &named) && placer.pick("p", "U-1", &named).is_err());
        assert_eq!(placer.pick("p", "U-1", &Requirements::default())?, "a");
        Ok(())
    }

    #[test]
    fn the_fewest_runs_then_the_name_and_picks_spread() -> R {
        let placer = Placer::default();
        let mut loaded = offer(&["c", "b", "a"])?;
        loaded.running.insert("a".to_owned(), 1);
        placer.publish(loaded);
        let picks = [
            placer.pick("p", "U-1", &Requirements::default())?,
            placer.pick("p", "U-2", &Requirements::default())?,
            placer.pick("p", "U-3", &Requirements::default())?,
        ];
        assert_eq!(picks, ["b", "c", "a"]);
        Ok(())
    }

    #[test]
    fn an_avoided_device_is_never_picked_and_a_unit_with_no_other_is_held() -> R {
        let placer = Placer::default();
        let needs = Requirements::default();
        assert!(!placer.must_hold("p", "U-1", &needs));
        for (names, expected) in [(&["a", "b"][..], Some("b")), (&["a"][..], None)] {
            let mut next = offer(names)?;
            next.avoid.insert("U-1".to_owned(), vec!["a".to_owned()]);
            next.running.insert("b".to_owned(), 5);
            placer.publish(next);
            assert_eq!(placer.must_hold("p", "U-1", &needs), expected.is_none());
            assert_eq!(placer.pick("p", "U-1", &needs).ok().as_deref(), expected);
        }
        // Another unit avoids nothing, and a project the device does not admit has nothing to wait for.
        assert!(!placer.must_hold("p", "U-2", &needs) && !placer.must_hold("other", "U-1", &needs));
        assert_eq!(placer.pick("p", "U-2", &needs)?, "a");
        Ok(())
    }

    #[test]
    fn a_device_with_no_free_place_is_passed_over() -> R {
        let placer = Placer::default();
        let needs = Requirements::default();
        for (names, second) in [(&["a", "b"][..], Some("b")), (&["a"][..], None)] {
            let mut next = offer(names)?;
            next.places.insert("a".to_owned(), 1);
            next.running.insert("b".to_owned(), 5);
            placer.publish(next);
            assert_eq!(placer.pick("p", "U-1", &needs)?, "a");
            assert_eq!(placer.must_hold("p", "U-2", &needs), second.is_none());
            assert_eq!(placer.can_take("p", &needs), second.is_some());
            assert_eq!(placer.pick("p", "U-2", &needs).ok().as_deref(), second);
        }
        Ok(())
    }

    #[test]
    fn returns_are_avoided_per_unit_until_the_device_is_confirmed_again() -> R {
        let path = std::env::temp_dir().join(format!("kapel-placer-{}.jsonl", std::process::id()));
        let _gone = std::fs::remove_file(&path);
        let mut core = Core::open(&path)?;
        record_run_queued(&mut core, "p", RunId(1), "U-1")?;
        record_run_queued(&mut core, "other", RunId(2), "U-2")?;
        let a = DeviceId::new("a").map_err(|e| e.to_string())?;
        let b = DeviceId::new("b").map_err(|e| e.to_string())?;
        for (device, run) in [(&a, 1), (&b, 1), (&a, 2)] {
            core.record(device_event(kind::RUN_RETURNED, device, json!({"run": run})))?;
        }
        let unit = |devices: &[&str]| {
            let devices = devices.iter().map(|d| (*d).to_owned()).collect();
            BTreeMap::from([("U-1".to_owned(), devices)])
        };
        assert_eq!(avoided(core.events_after(0), "p"), unit(&["a", "b"]));
        core.record(device_event("device_confirmed", &a, json!({})))?;
        assert_eq!(avoided(core.events_after(0), "p"), unit(&["b"]));
        core.record(device_event(kind::RUN_RETURNED, &a, json!({"run": 1})))?;
        assert_eq!(avoided(core.events_after(0), "p"), unit(&["b", "a"]));
        std::fs::remove_file(&path)?;
        Ok(())
    }
}
