//! Wave progress recorded in the journal.

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, Recorded};
use kapel_model::Role;
use kapel_plan::{WaveEvent, WaveEventKind};
use serde_json::json;

/// The journal event for a wave start or end of the project (R-049): kind wave_started or wave_ended, by the center,
/// with the wave number and the units of the wave.
pub fn wave_event(project: &str, ev: WaveEvent, units: &[String]) -> Event {
    let kind = match ev.kind {
        WaveEventKind::Started => "wave_started",
        WaveEventKind::Ended => "wave_ended",
    };
    let data = json!({"wave": ev.wave, "units": units});
    draft_in(project, kind, Role::Center, None, data)
}

/// Appends the wave event of the project to the journal through the core.
pub fn record_wave(core: &mut Core, project: &str, ev: WaveEvent, units: &[String]) -> Result<(), CoreError> {
    core.record(wave_event(project, ev, units)).map(|_| ())
}

/// The wave events of the project, in journal order.
pub fn wave_events<'a>(events: &'a [Recorded], project: &'a str) -> impl DoubleEndedIterator<Item = WaveEvent> + 'a {
    events.iter().filter_map(move |rec| {
        let e = rec.event();
        let kind = match e.kind.as_str() {
            "wave_started" => WaveEventKind::Started,
            "wave_ended" => WaveEventKind::Ended,
            _ => return None,
        };
        let wave = u32::try_from(e.data.as_ref()?.get("wave")?.as_u64()?).ok()?;
        (e.project == project).then_some(WaveEvent { kind, wave })
    })
}

/// The last wave event of the project, or None when there is none.
pub fn last_wave(events: &[Recorded], project: &str) -> Option<WaveEvent> {
    wave_events(events, project).next_back()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;

    fn ev(kind: WaveEventKind, wave: u32) -> WaveEvent {
        WaveEvent { kind, wave }
    }

    fn open_core(name: &str) -> Result<(TestDir, Core), CoreError> {
        let dir = TestDir::new("wave", name).map_err(|_| CoreError::SeqExhausted)?;
        let core = Core::open(&dir.join("journal.jsonl"))?;
        Ok((dir, core))
    }

    #[test]
    fn wave_event_has_kind_who_and_number() {
        let e = wave_event("p", ev(WaveEventKind::Ended, 3), &["U-1".to_string()]);
        assert_eq!((e.kind.as_str(), e.who.role), ("wave_ended", Role::Center));
        assert_eq!(e.data, Some(json!({"wave": 3, "units": ["U-1"]})));
        assert_eq!(e.project, "p");
    }

    #[test]
    fn last_wave_reads_back_the_latest_event() -> Result<(), CoreError> {
        let (_dir, mut core) = open_core("latest")?;
        record_wave(&mut core, "p", ev(WaveEventKind::Started, 3), &[])?;
        record_wave(&mut core, "p", ev(WaveEventKind::Ended, 3), &[])?;
        assert_eq!(last_wave(core.events_after(0), "p"), Some(ev(WaveEventKind::Ended, 3)));
        record_wave(&mut core, "p", ev(WaveEventKind::Started, 4), &[])?;
        record_wave(&mut core, "other", ev(WaveEventKind::Started, 9), &[])?;
        assert_eq!(
            last_wave(core.events_after(0), "p"),
            Some(ev(WaveEventKind::Started, 4))
        );
        Ok(())
    }

    #[test]
    fn last_wave_of_an_empty_journal_is_none() {
        assert_eq!(last_wave(&[], "p"), None);
    }
}
