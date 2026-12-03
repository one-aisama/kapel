//! The owner's word given on its own: device admission, security elements and project weight (R-020).

use crate::backend::registered;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_link::{Done, Reply};
use kapel_metrics::settings::PROJECT_WEIGHT_PREFIX;
use kapel_wire::settingslog::{SettingsLogError, change_setting, settings_from_events};
use kapel_wire::word::record_word;
use kapel_word::{Origin, Subject, Verdict, WordKind, WordRecorder};

pub(crate) const KINDS: [WordKind; 4] = [
    WordKind::DeviceAdmission,
    WordKind::SecurityBan,
    WordKind::SecurityClassChange,
    WordKind::ProjectWeight,
];

fn refused(text: impl Into<String>) -> Refusal {
    Refusal::Refused(text.into())
}

fn settings_refusal(error: SettingsLogError) -> Refusal {
    match error {
        SettingsLogError::Core(e) => Refusal::Unavailable(e.to_string()),
        other => refused(other.to_string()),
    }
}

/// Records the owner's yes or no of the kind named `kind`; a project weight also changes its setting, all or nothing.
pub fn give(
    core: &mut Core,
    project: &str,
    kind: &str,
    target: &str,
    reply: &Reply,
    now_ms: u64,
) -> Result<Done, Refusal> {
    let kind = KINDS.into_iter().find(|k| k.machine_name() == kind);
    let kind = kind.ok_or_else(|| refused("no owner action for this kind of word"))?;
    if !registered(core.events_after(0), project) {
        return Err(refused(format!("no project {project}")));
    }
    if target.trim().is_empty() {
        return Err(refused("the word has no target"));
    }
    let (text, verdict, reason) = match reply {
        Reply::Yes { text } => (text.clone(), Verdict::Yes, None),
        Reply::No { reason } => (reason.clone(), Verdict::No, Some(reason.clone())),
        _ => return Err(refused("the word is a yes or a no")),
    };
    let weight = if kind == WordKind::ProjectWeight {
        let number = target.trim().parse::<u64>().ok().filter(|n| *n >= 1);
        let number = number.filter(|_| verdict == Verdict::Yes);
        Some(number.ok_or_else(|| refused("a project weight is a yes to a whole number of 1 or more"))?)
    } else {
        None
    };
    let subject = Subject {
        project: project.into(),
        target: weight.map_or_else(|| target.into(), |n| n.to_string()),
    };
    let origin = Origin::OwnerPanel { panel: "tui".into() };
    let word = WordRecorder::new()
        .record(origin, kind, text, subject, now_ms, Some(verdict), reason, None)
        .map_err(|e| refused(format!("{e:?}")))?;
    core.batch(|core| {
        if let Some(number) = weight {
            let mut settings = settings_from_events(core.events_after(0), project)?;
            let name = format!("{PROJECT_WEIGHT_PREFIX}{project}");
            change_setting(core, &mut settings, project, &name, number, "owner", &word.text, now_ms)?;
        }
        record_word(core, &word).map_err(SettingsLogError::from)
    })
    .map_err(settings_refusal)?;
    let seq = core.events_after(0).last().map(|r| r.event().seq);
    Ok(Done { seq })
}
