//! The pick of the device of a new line: the desk offers, the harness picks (R-063, R-067, R-115).

use kapel_device::DeviceCard;
use kapel_device::fit::admits;
use kapel_runs::device::{DeviceView, Fit, fit};
use kapel_runs::run::Requirements;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// What the desk offers: the devices, their cards and running runs, and the devices each unit should avoid.
#[derive(Default)]
pub struct Offer {
    pub views: Vec<DeviceView>,
    pub cards: BTreeMap<String, DeviceCard>,
    pub running: BTreeMap<String, usize>,
    pub avoid: BTreeMap<String, Vec<String>>,
    pub min_free_cpu: u8,
}

/// The latest offer, shared between the desk and the harness.
#[derive(Clone, Default)]
pub struct Placer(Arc<Mutex<Offer>>);

impl Placer {
    fn offer(&self) -> MutexGuard<'_, Offer> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces the offer with the desk's latest one.
    pub fn publish(&self, offer: Offer) {
        *self.offer() = offer;
    }

    /// R-063, R-067, R-115: the fitting device with the fewest runs, one the unit avoids only when no other fits.
    pub fn pick(&self, project: &str, unit: &str) -> Result<String, String> {
        let mut offer = self.offer();
        let avoid = offer.avoid.get(unit);
        let fitting = offer.views.iter().filter(|view| {
            offer.cards.get(&view.name).is_some_and(|card| admits(card, project))
                && fit(&Requirements::default(), view, offer.min_free_cpu) == Fit::Fits
        });
        let best = fitting.map(|view| &view.name).min_by_key(|&name| {
            let avoided = avoid.is_some_and(|devices| devices.contains(name));
            (avoided, offer.running.get(name).copied().unwrap_or(0), name)
        });
        let Some(name) = best.cloned() else {
            return Err(format!("no device can take the line of unit {unit} of {project}"));
        };
        *offer.running.entry(name.clone()).or_default() += 1;
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_device::parse_devices;
    use kapel_runs::run::Os;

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
    fn the_fewest_runs_then_the_name_and_picks_spread() -> R {
        let placer = Placer::default();
        let mut loaded = offer(&["c", "b", "a"])?;
        loaded.running.insert("a".to_owned(), 1);
        placer.publish(loaded);
        let picks = [
            placer.pick("p", "U-1")?,
            placer.pick("p", "U-2")?,
            placer.pick("p", "U-3")?,
        ];
        assert_eq!(picks, ["b", "c", "a"]);
        Ok(())
    }

    #[test]
    fn an_avoided_device_is_used_only_when_no_other_fits() -> R {
        let placer = Placer::default();
        for (names, expected) in [(&["a", "b"][..], "b"), (&["a"][..], "a")] {
            let mut next = offer(names)?;
            next.avoid.insert("U-1".to_owned(), vec!["a".to_owned()]);
            next.running.insert("b".to_owned(), 5);
            placer.publish(next);
            assert_eq!(placer.pick("p", "U-1")?, expected);
        }
        Ok(())
    }
}
