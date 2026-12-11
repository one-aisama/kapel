//! Records that a wave of the project begins and ends, and which items stay open over waves (R-049, R-043).

use kapel_core::core::Core;
use kapel_journal::{Event, Recorded, State};
use kapel_model::{Role, UnitStatus};
use kapel_plan::{PlanFile, WaveEvent, WaveEventKind};
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::wave::{last_wave, wave_event, wave_events};
use serde_json::json;
use std::collections::{BTreeSet, HashMap};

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
        let mut event = wave_event(project, ended, &units_of(plan, last.wave));
        if let Some(data) = &mut event.data {
            data["open_items"] = json!(open_items(core.events_after(0), project, plan, last.wave));
        }
        record(core, event);
    }
    record_stalled(core, project);
    let units = units_of(plan, plan.wave);
    let Some(start) = kapel_plan::wave_started(plan.wave, &units) else {
        return;
    };
    let events = core.events_after(0);
    let ended = wave_events(events, project).any(|e| e.kind == WaveEventKind::Ended && e.wave == plan.wave);
    if !ended && last_wave(events, project) != Some(start) {
        record(core, wave_event(project, start, &units));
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
    let state = State::shared(events);
    let status = |id: &str| state.status_in(project, id).unwrap_or(UnitStatus::InList);
    let made = center_made(events, project);
    let ids = units_of(plan, wave);
    let own = plan
        .units
        .iter()
        .filter(|u| ids.contains(&u.id) && !made.contains(&u.item));
    let units: Vec<_> = own.map(|u| (u.id.clone(), status(&u.id))).collect();
    kapel_plan::wave_ended(&units, asked)
}

/// The ids of the items the center made: rule_item_added, plan_item_added, and a plan_change "added" by the center
/// that has neither an entry nor a source (fix and safety-net items); an item of the owner is not among them.
fn center_made(events: &[Recorded], project: &str) -> BTreeSet<String> {
    let ours = events.iter().map(Recorded::event).filter(|e| e.project == project);
    let id = |e: &Event| {
        let data = e.data.as_ref()?;
        let key = match e.kind.as_str() {
            "rule_item_added" => "item",
            "plan_item_added" => "id",
            "plan_change" if e.who.role == Role::Center && data["change"] == "added" => {
                let own = data.get("entry").is_none() && data.get("source").is_none();
                own.then_some("item")?
            }
            _ => return None,
        };
        data[key].as_str().map(str::to_string)
    };
    ours.filter_map(id).collect()
}

/// The items of the wave with a unit that is not done; a dropped unit that was cut into parts does not count.
fn open_items<'a>(events: &[Recorded], project: &str, plan: &'a PlanFile, wave: u32) -> BTreeSet<&'a str> {
    let state = State::shared(events);
    let cut = |id: &str| {
        events.iter().map(Recorded::event).any(|e| {
            e.kind == "center_decision"
                && e.project == project
                && e.unit.as_deref() == Some(id)
                && e.data.as_ref().is_some_and(|d| d["outcome"] == "cut")
        })
    };
    let open = |id: &str| match state.status_in(project, id) {
        Some(UnitStatus::Done) => false,
        Some(UnitStatus::Dropped) => !cut(id),
        _ => true,
    };
    let ids = units_of(plan, wave);
    let units = plan.units.iter().filter(|u| ids.contains(&u.id) && open(&u.id));
    units.map(|u| u.item.as_str()).collect()
}

/// Records item_stalled for each item that the last stalled_waves or more ended waves of the project in a row list as
/// open; once per item after the last end, so that a record that failed is tried next turn.
fn record_stalled(core: &mut Core, project: &str) {
    let events = core.events_after(0);
    let ours = |r: &Recorded, kind: &str| r.event().project == project && r.event().kind == kind;
    let Some(last) = events.iter().rposition(|r| ours(r, "wave_ended")) else {
        return;
    };
    let newest_first = events[..=last].iter().rev().filter(|r| ours(r, "wave_ended"));
    let ends: Vec<Vec<&str>> = newest_first
        .map(|r| {
            let listed = r.event().data.as_ref().and_then(|d| d["open_items"].as_array());
            listed.into_iter().flatten().filter_map(|item| item.as_str()).collect()
        })
        .collect();
    let in_a_row = |item: &str| ends.iter().take_while(|open| open.contains(&item)).count() as u32;
    let history: HashMap<String, u32> = ends
        .iter()
        .take(1)
        .flatten()
        .map(|item| (item.to_string(), in_a_row(item)))
        .collect();
    let settings = settings_from_events(events, project).unwrap_or_default();
    let threshold = settings.get("stalled_waves").unwrap_or(2);
    let recorded = |item: &str| {
        let mut since = events[last..].iter().filter(|r| ours(r, "item_stalled"));
        since.any(|r| r.event().data.as_ref().is_some_and(|d| d["item"] == item))
    };
    let due: Vec<_> = kapel_plan::stalled_items(&history, u32::try_from(threshold).unwrap_or(u32::MAX))
        .into_iter()
        .filter(|item| !recorded(item))
        .map(|item| json!({"item": item, "waves": history.get(&item)}))
        .collect();
    for data in due {
        let event =
            json!({"seq": 0, "kind": "item_stalled", "project": project, "who": {"role": "program"}, "data": data});
        match serde_json::from_value(event) {
            Ok(event) => record(core, event),
            Err(error) => eprintln!("kapel serve: a stalled item is not recorded: {error}"),
        }
    }
}

fn record(core: &mut Core, event: Event) {
    if let Err(error) = core.record(event) {
        eprintln!("kapel serve: a wave event is not recorded: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use serde_json::Value;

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
        ours.map(|e| {
            let mut data = e.data.clone().unwrap_or_default();
            data.as_object_mut().map(|d| d.remove("open_items"));
            (e.kind.clone(), data)
        })
        .collect()
    }

    /// The data of each event of the kind.
    fn data_of(core: &Core, kind: &str) -> Vec<Value> {
        let events = core.events_after(0).iter().map(Recorded::event);
        let ours = events.filter(|e| e.kind == kind);
        ours.filter_map(|e| e.data.clone()).collect()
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

    #[test]
    fn the_units_of_a_center_made_item_do_not_hold_the_end_but_stay_in_the_record() -> R {
        let dir = TestDir::new("kapel-wavekeeper", "made")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let mut plan = plan(1)?;
        let (mut item, mut unit) = (plan.items[0].clone(), plan.units[0].clone());
        (item.id, unit.id, unit.item) = ("RULE-1".into(), "U-6".into(), "RULE-1".into());
        plan.items.push(item);
        plan.units.push(unit);
        record_json(&mut core, "rule_item_added", None, json!({"item": "RULE-1"}))?;
        keep(&mut core, "p", &plan);
        for id in FIRST {
            record_json(&mut core, "status", Some(id), json!({"status": "done"}))?;
        }
        keep(&mut core, "p", &plan);
        let all = ["U-1", "U-2", "U-3", "U-4", "U-6"];
        assert_eq!(waves(&core), [of("wave_started", 1, &all), of("wave_ended", 1, &all)]);
        assert_eq!(data_of(&core, "wave_ended")[0]["open_items"], json!(["RULE-1"]));
        Ok(())
    }

    #[test]
    fn items_added_by_the_center_are_center_made_and_those_of_the_owner_are_not() -> R {
        let dir = TestDir::new("kapel-wavekeeper", "kinds")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        record_json(&mut core, "plan_item_added", None, json!({"id": "SAFE-1"}))?;
        record_json(
            &mut core,
            "plan_change",
            None,
            json!({"change": "added", "item": "FIX-1"}),
        )?;
        record_json(
            &mut core,
            "plan_change",
            None,
            json!({"change": "added", "item": "U-9", "entry": {}}),
        )?;
        let owner = json!({"seq": 0, "kind": "plan_change", "project": "p", "who": {"role": "owner"},
            "data": {"change": "added", "item": "OWN-1"}});
        core.record(serde_json::from_value::<Event>(owner)?)?;
        assert_eq!(
            center_made(core.events_after(0), "p"),
            BTreeSet::from(["FIX-1".into(), "SAFE-1".into()])
        );
        Ok(())
    }

    #[test]
    fn a_wave_of_center_made_items_only_ends_when_the_center_asks() -> R {
        let dir = TestDir::new("kapel-wavekeeper", "only")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        let plan = plan(1)?;
        record_json(&mut core, "rule_item_added", None, json!({"item": "P-1"}))?;
        for id in FIRST {
            record_json(&mut core, "status", Some(id), json!({"status": "done"}))?;
        }
        keep(&mut core, "p", &plan);
        keep(&mut core, "p", &plan);
        assert_eq!(waves(&core).len(), 1);
        record_json(&mut core, "wave_end_asked", None, json!({"wave": 1}))?;
        keep(&mut core, "p", &plan);
        assert_eq!(waves(&core)[1..], [of("wave_ended", 1, &FIRST)]);
        Ok(())
    }

    #[test]
    fn an_item_open_in_two_ended_waves_is_recorded_once_and_a_closed_one_is_not() -> R {
        let dir = TestDir::new("kapel-wavekeeper", "stalled")?;
        let mut core = Core::open(&dir.join("journal.jsonl"))?;
        // Both items move on to the next wave; U-4 and U-5 are the units of P-2.
        let moved = |wave| -> R<PlanFile> {
            let mut plan = plan(1)?;
            plan.wave = wave;
            plan.items.iter_mut().for_each(|i| i.wave = wave);
            plan.units.iter_mut().skip(3).for_each(|u| u.item = "P-2".to_string());
            Ok(plan)
        };
        keep(&mut core, "p", &moved(1)?);
        record_json(&mut core, "wave_end_asked", None, json!({"wave": 1}))?;
        keep(&mut core, "p", &moved(1)?);
        assert_eq!(data_of(&core, "wave_ended")[0]["open_items"], json!(["P-1", "P-2"]));
        assert!(data_of(&core, "item_stalled").is_empty());
        record_json(&mut core, "status", Some("U-4"), json!({"status": "dropped"}))?;
        record_json(&mut core, "center_decision", Some("U-4"), json!({"outcome": "cut"}))?;
        record_json(&mut core, "status", Some("U-5"), json!({"status": "done"}))?;
        keep(&mut core, "p", &moved(2)?);
        record_json(&mut core, "wave_end_asked", None, json!({"wave": 2}))?;
        keep(&mut core, "p", &moved(2)?);
        keep(&mut core, "p", &moved(2)?);
        assert_eq!(data_of(&core, "wave_ended")[1]["open_items"], json!(["P-1"]));
        assert_eq!(data_of(&core, "item_stalled"), [json!({"item": "P-1", "waves": 2})]);
        Ok(())
    }
}
