//! Wave progress recorded in the journal.

use crate::base::draft_in;
use kapel_core::core::{Core, CoreError};
use kapel_journal::{Event, KAPEL_WIDE, Recorded};
use kapel_model::Role;
use kapel_plan::{WaveEvent, WaveEventKind};
use serde_json::json;

/// The journal event for a wave start or end (R-049): kind wave_started or wave_ended, by the center.
pub fn wave_event(ev: WaveEvent) -> Event {
    let kind = match ev.kind {
        WaveEventKind::Started => "wave_started",
        WaveEventKind::Ended => "wave_ended",
    };
    draft_in(KAPEL_WIDE, kind, Role::Center, None, json!({"wave": ev.wave}))
}

/// Appends the wave event to the journal through the core.
pub fn record_wave(core: &mut Core, ev: WaveEvent) -> Result<(), CoreError> {
    core.record(wave_event(ev)).map(|_| ())
}

/// The last wave event in the journal, or None when there is none.
pub fn last_wave(events: &[Recorded]) -> Option<WaveEvent> {
    events.iter().rev().find_map(|rec| {
        let e = rec.event();
        let kind = match e.kind.as_str() {
            "wave_started" => WaveEventKind::Started,
            "wave_ended" => WaveEventKind::Ended,
            _ => return None,
        };
        let wave = u32::try_from(e.data.as_ref()?.get("wave")?.as_u64()?).ok()?;
        Some(WaveEvent { kind, wave })
    })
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
        let e = wave_event(ev(WaveEventKind::Ended, 3));
        assert_eq!((e.kind.as_str(), e.who.role), ("wave_ended", Role::Center));
        assert_eq!(e.data, Some(json!({"wave": 3})));
        assert_eq!(e.project, KAPEL_WIDE);
    }

    #[test]
    fn last_wave_reads_back_the_latest_event() -> Result<(), CoreError> {
        let (_dir, mut core) = open_core("latest")?;
        record_wave(&mut core, ev(WaveEventKind::Started, 3))?;
        record_wave(&mut core, ev(WaveEventKind::Ended, 3))?;
        assert_eq!(last_wave(core.events_after(0)), Some(ev(WaveEventKind::Ended, 3)));
        record_wave(&mut core, ev(WaveEventKind::Started, 4))?;
        assert_eq!(last_wave(core.events_after(0)), Some(ev(WaveEventKind::Started, 4)));
        Ok(())
    }

    #[test]
    fn last_wave_of_an_empty_journal_is_none() {
        assert_eq!(last_wave(&[]), None);
    }
}
