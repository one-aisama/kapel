//! Records that a wave of the project begins and ends (R-049).

use kapel_core::core::Core;
use kapel_journal::{Recorded, State};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{PlanFile, WaveEvent, WaveEventKind};
use kapel_wire::wave::{last_wave, record_wave, wave_events};

/// Ends the started wave when it is over, then starts the wave of the plan if the journal of the project has
/// neither its start as the last wave event nor its end. A record that fails is printed and tried next turn.
pub fn keep(core: &mut Core, project: &str, plan: &PlanFile) {
    if let Some(last) = last_wave(core.events_after(0), project)
        && last.kind == WaveEventKind::Started
        && over(core.events_after(0), project, plan, last.wave)
    {
        let ended = WaveEvent {
            kind: WaveEventKind::Ended,
            wave: last.wave,
        };
        record(core, project, ended, &units_of(plan, last.wave));
    }
    let units = units_of(plan, plan.wave);
    let Some(start) = kapel_plan::wave_started(plan.wave, &units) else {
        return;
    };
    let events = core.events_after(0);
    let ended = wave_events(events, project).any(|e| e.kind == WaveEventKind::Ended && e.wave == plan.wave);
    if !ended && last_wave(events, project) != Some(start) {
        record(core, project, start, &units);
    }
}

/// The ids of the plan units whose item has the wave.
fn units_of(plan: &PlanFile, wave: u32) -> Vec<String> {
    let in_wave = |item: &str| plan.items.iter().any(|i| i.id == item && i.wave == wave);
    let units = plan.units.iter().filter(|u| in_wave(&u.item));
    units.map(|u| u.id.clone()).collect()
}

/// Whether every unit of the wave is final or the center asked to end the wave; a unit without a status is not final.
fn over(events: &[Recorded], project: &str, plan: &PlanFile, wave: u32) -> bool {
    let asked = events.iter().map(Recorded::event).any(|e| {
        e.kind == "wave_end_asked"
            && e.project == project
            && e.who.role == Role::Center
            && e.data.as_ref().is_some_and(|d| d["wave"] == wave)
    });
    let state = State::from_events(events);
    let status = |id: &str| state.status_in(project, id).unwrap_or(UnitStatus::InList);
    let units: Vec<_> = units_of(plan, wave)
        .into_iter()
        .map(|id| (id.clone(), status(&id)))
        .collect();
    kapel_plan::wave_ended(&units, asked)
}

fn record(core: &mut Core, project: &str, event: WaveEvent, units: &[String]) {
    if let Err(error) = record_wave(core, project, event, units) {
        eprintln!("kapel serve: a wave event is not recorded: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use kapel_journal::Event;
    use serde_json::{Value, json};

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn plan(wave: u32) -> R<PlanFile> {
        let unit = |id, item| {
            format!("[[unit]]\nid = \"{id}\"\nitem = \"{item}\"\ntitle = \"t\"\nfiles = []\nsize = 1\nwhat = \"w\"\n")
        };
        let items = r#"item = [{ id = "P-1", title = "t", parent = [], wave = 1 },
            { id = "P-2", title = "t", parent = [], wave = 2 }]"#;
        let first: String = ["U-1", "U-2", "U-3", "U-4"].map(|id| unit(id, "P-1")).concat();
        let text = format!("wave = {wave}\n{items}\n{first}{}", unit("U-5", "P-2"));
        Ok(kapel_plan::parse_plan(&text).map_err(|e| format!("{e:?}"))?)
    }

    fn record_json(core: &mut Core, kind: &str, unit: Option<&str>, data: Value) -> R {
        let mut event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": "center"}, "data": data});
        if let Some(unit) = unit {
            event["unit"] = json!(unit);
        }
        core.record(serde_json::from_value::<Event>(event)?)?;
        Ok(())
    }

    /// Kind and data of each wave event of the journal, all under the project.
    fn waves(core: &Core) -> Vec<(String, Value)> {
        let events = core.events_after(0).iter().map(Recorded::event);
        let ours = events.filter(|e| e.project == "p" && ["wave_started", "wave_ended"].contains(&e.kind.as_str()));
        ours.map(|e| (e.kind.clone(), e.data.clone().unwrap_or_default()))
            .collect()
    }

    fn of(kind: &str, wave: u32, units: &[&str]) -> (String, Value) {
        (kind.to_string(), json!({"wave": wave, "units": units}))
    }

    const FIRST: [&str; 4] = ["U-1", "U-2", "U-3", "U-4"];

    #[test]
    fn a_start_is_recorded_once_and_the_end_when_every_unit_is_final() -> R {
        let dir = TestDir::new("kapel-wavekeeper", "final")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let plan = plan(1)?;
        keep(&mut core, "p", &plan);
        keep(&mut core, "p", &plan);
        assert_eq!(waves(&core), [of("wave_started", 1, &FIRST)]);
        for (id, status) in FIRST.iter().zip(["done", "dropped", "stuck", "rolled_back"]) {
            assert_eq!(waves(&core).len(), 1);
            record_json(&mut core, "status", Some(id), json!({"status": status}))?;
            keep(&mut core, "p", &plan);
        }
        keep(&mut core, "p", &plan);
        assert_eq!(
            waves(&core),
            [of("wave_started", 1, &FIRST), of("wave_ended", 1, &FIRST)]
        );
        Ok(())
    }

    #[test]
    fn the_center_record_ends_the_wave_and_a_higher_wave_starts_the_next() -> R {
        let dir = TestDir::new("kapel-wavekeeper", "asked")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        keep(&mut core, "p", &plan(1)?);
        record_json(&mut core, "wave_end_asked", None, json!({"wave": 2}))?;
        keep(&mut core, "p", &plan(1)?);
        assert_eq!(waves(&core).len(), 1);
        record_json(&mut core, "wave_end_asked", None, json!({"wave": 1}))?;
        keep(&mut core, "p", &plan(1)?);
        assert_eq!(waves(&core)[1..], [of("wave_ended", 1, &FIRST)]);
        keep(&mut core, "p", &plan(2)?);
        assert_eq!(waves(&core)[2..], [of("wave_started", 2, &["U-5"])]);
        Ok(())
    }
}
