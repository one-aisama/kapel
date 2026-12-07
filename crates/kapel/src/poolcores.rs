//! The free cores of the device pool, which cap the merge window (R-074).

use crate::placer::Placer;

/// R-074: this machine's cores plus the free cores of every device of the offer (card cores times free
/// processor percent, rounded down), never below 1; without a placer the machine's cores alone.
pub fn free_cores(capacity: Option<&Placer>, local_cores: u32) -> u32 {
    let Some(placer) = capacity else {
        return local_cores.max(1);
    };
    let offer = placer.offer();
    let devices: u32 = offer
        .views
        .iter()
        .filter_map(|view| {
            let card = offer.cards.get(&view.name)?;
            Some(card.processor.cores * u32::from(view.free_cpu_percent.min(100)) / 100)
        })
        .sum();
    local_cores.saturating_add(devices).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placer::Offer;
    use kapel_device::parse_devices;
    use kapel_runs::device::DeviceView;
    use kapel_runs::run::Os;

    fn device(name: &str, cores: u32, free_cpu_percent: u8) -> (DeviceView, kapel_device::DeviceCard) {
        let text = format!(
            "[[device]]\nid = \"{name}\"\nos = \"linux\"\nos_version = \"1\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [\"p\"]\nkind = \"own\"\n\
             [device.processor]\ncores = {cores}\nmodel = \"cpu-x\"\n[device.programs]\n"
        );
        let view = DeviceView {
            name: name.to_owned(),
            os: Os::Linux,
            programs: Default::default(),
            total_memory_mb: 1024,
            free_memory_mb: 1024,
            free_cpu_percent,
        };
        (view, parse_devices(&text).unwrap().remove(0))
    }

    fn placer(devices: Vec<(DeviceView, kapel_device::DeviceCard)>) -> Placer {
        let mut offer = Offer::default();
        for (view, card) in devices {
            offer.cards.insert(view.name.clone(), card);
            offer.views.push(view);
        }
        let placer = Placer::default();
        placer.publish(offer);
        placer
    }

    #[test]
    fn without_a_placer_only_the_machine_counts() {
        assert_eq!(free_cores(None, 8), 8);
        assert_eq!(free_cores(None, 0), 1);
    }

    #[test]
    fn free_cores_of_the_offer_are_added_rounded_down() {
        let placer = placer(vec![device("a", 8, 50), device("b", 6, 50), device("c", 4, 0)]);
        assert_eq!(free_cores(Some(&placer), 4), 4 + 4 + 3);
    }

    #[test]
    fn an_empty_offer_and_no_cores_give_one() {
        assert_eq!(free_cores(Some(&placer(Vec::new())), 0), 1);
    }
}
