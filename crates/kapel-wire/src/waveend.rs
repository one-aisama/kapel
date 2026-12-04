//! The center's record that ends the started wave of a project (R-049).

use crate::base::draft_in;
use crate::centerapply::ApplyError;
use crate::wave::last_wave;
use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_model::Role;
use kapel_plan::WaveEventKind;
use serde_json::json;

/// Records wave_end_asked by the center's session for the started wave of the project; a wave already asked to end
/// gets no second record. A blank reason or no started wave is refused and records nothing.
pub fn ask(core: &mut Core, project: &str, session: &str, reason: &str) -> Result<(), ApplyError> {
    if reason.trim().is_empty() {
        return Err(ApplyError::Refused("ending a wave needs a reason".to_string()));
    }
    let events = core.events_after(0);
    let last = last_wave(events, project);
    let Some(started) = last.filter(|w| w.kind == WaveEventKind::Started) else {
        return Err(ApplyError::Refused(format!(
            "project {project} has no started wave to end"
        )));
    };
    let asked = events.iter().map(Recorded::event).any(|e| {
        e.kind == "wave_end_asked"
            && e.project == project
            && e.who.role == Role::Center
            && e.data.as_ref().is_some_and(|d| d["wave"] == started.wave)
    });
    if asked {
        return Ok(());
    }
    let data = json!({"wave": started.wave, "reason": reason});
    let mut event = draft_in(project, "wave_end_asked", Role::Center, None, data);
    event.who.session = Some(session.to_string());
    core.record(event)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use crate::wave::record_wave;
    use kapel_journal::Event;
    use kapel_plan::WaveEvent;

    type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

    fn wave(core: &mut Core, project: &str, kind: WaveEventKind, wave: u32) -> R {
        record_wave(core, project, WaveEvent { kind, wave }, &[])?;
        Ok(())
    }

    /// The wave_end_asked events of the journal.
    fn asked(core: &Core) -> Vec<&Event> {
        let events = core.events_after(0).iter().map(Recorded::event);
        events.filter(|e| e.kind == "wave_end_asked").collect()
    }

    fn refused(result: Result<(), ApplyError>, told: &str) -> bool {
        matches!(result, Err(ApplyError::Refused(m)) if m.contains(told))
    }

    #[test]
    fn a_started_wave_is_asked_to_end_once_by_the_center() -> R {
        let dir = TestDir::new("waveend", "once")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        wave(&mut core, "p", WaveEventKind::Started, 3)?;
        wave(&mut core, "other", WaveEventKind::Started, 7)?;
        assert_eq!(ask(&mut core, "p", "s-1", "enough"), Ok(()));
        assert_eq!(ask(&mut core, "p", "s-2", "again"), Ok(()));
        let found = asked(&core);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].project.as_str(), found[0].who.role), ("p", Role::Center));
        assert_eq!(found[0].who.session.as_deref(), Some("s-1"));
        assert_eq!(found[0].data, Some(json!({"wave": 3, "reason": "enough"})));
        wave(&mut core, "p", WaveEventKind::Ended, 3)?;
        wave(&mut core, "p", WaveEventKind::Started, 4)?;
        assert_eq!(ask(&mut core, "p", "s-2", "next"), Ok(()));
        assert_eq!(asked(&core).len(), 2);
        Ok(())
    }

    #[test]
    fn a_blank_reason_is_refused_and_records_nothing() -> R {
        let dir = TestDir::new("waveend", "blank")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        wave(&mut core, "p", WaveEventKind::Started, 1)?;
        assert!(refused(ask(&mut core, "p", "s-1", " \n"), "needs a reason"));
        assert!(asked(&core).is_empty());
        Ok(())
    }

    #[test]
    fn no_started_wave_is_refused_and_records_nothing() -> R {
        let dir = TestDir::new("waveend", "none")?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        wave(&mut core, "other", WaveEventKind::Started, 1)?;
        assert!(refused(ask(&mut core, "p", "s-1", "enough"), "no started wave"));
        wave(&mut core, "p", WaveEventKind::Started, 1)?;
        wave(&mut core, "p", WaveEventKind::Ended, 1)?;
        assert!(refused(ask(&mut core, "p", "s-1", "enough"), "no started wave"));
        assert!(asked(&core).is_empty());
        Ok(())
    }
}
