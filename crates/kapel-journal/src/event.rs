//! Event envelope per R-100: the event fields and a record with a time set only by the journal.

use kapel_model::{EnvValue, Role, RunOutcome};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Project of an event that is about no project (core, devices, usage meter).
/// Project registration refuses a blank name, so no real project collides.
pub const KAPEL_WIDE: &str = "";

/// Kind of the event that holds the hot spots of an existing project (R-111); its data is [`HotSpotsFound`].
pub const HOT_SPOTS_FOUND: &str = "hot_spots_found";

/// A file path and the number of commits that changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub path: String,
    pub changes: u32,
}

/// The most changed files, ranked, in the history up to `commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotSpotsFound {
    pub spots: Vec<Spot>,
    pub commit: String,
}

/// Who made the event (R-100): role, session number, environment with version, model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Who {
    pub role: Role,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<EnvValue<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<EnvValue<String>>,
}

/// Event envelope without time. Optional fields are omitted from JSON when empty.
/// It has no time field: the journal stamps it on write (see `Recorded`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub seq: u64,
    pub kind: String,
    pub project: String,
    pub who: Who,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub package_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<RunOutcome>,
    /// Number of another event that caused this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

/// Times of an ended entry (ms since epoch), set by the program (R-100).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Times {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queued_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_ms: Option<u64>,
    pub finished_ms: u64,
}

/// An event as stored: the event plus the write time (ms since epoch) set by the journal.
/// It is `Serialize` only: no public way to build it from JSON, so time cannot be set from outside.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Recorded {
    at_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    times: Option<Times>,
    #[serde(flatten)]
    event: Event,
}

#[derive(Deserialize)]
struct Stored {
    at_ms: u64,
    times: Option<Times>,
    #[serde(flatten)]
    event: Event,
}

/// Reads a stored line back (journal internals only).
pub(crate) fn parse_stored(text: &str) -> Result<Recorded, serde_json::Error> {
    serde_json::from_str(text).map(|s: Stored| Recorded {
        times: s.times,
        ..Recorded::stamp(s.event, s.at_ms)
    })
}

impl Recorded {
    pub(crate) fn stamp(event: Event, at_ms: u64) -> Self {
        Self {
            at_ms,
            times: None,
            event,
        }
    }

    pub(crate) fn timed(mut self, times: Option<Times>) -> Self {
        self.times = times;
        self
    }

    pub fn at_ms(&self) -> u64 {
        self.at_ms
    }

    pub fn event(&self) -> &Event {
        &self.event
    }

    pub fn times(&self) -> Option<&Times> {
        self.times.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> Event {
        let v = serde_json::json!({"seq": 1, "kind": "unit_started", "project": "kapel", "who": {"role": "program"}});
        serde_json::from_value(v).unwrap()
    }

    fn full() -> Event {
        let mut e = minimal();
        e.who.session = Some("s7".into());
        e.who.env = Some(EnvValue::Value("claude-code 2.1".into()));
        e.who.model = Some(EnvValue::NoData("codex".into()));
        e.unit = Some("U-004".into());
        e.attempt = Some(2);
        e.run = Some("r1".into());
        e.device = Some("pc".into());
        e.commit = Some("v3".into());
        e.package_version = Some("1.0.0".into());
        e.outcome = Some(RunOutcome::Red);
        e.cause = Some(0);
        e.data = Some(serde_json::json!({"k": [1, 2]}));
        e
    }

    #[test]
    fn roundtrip_full_and_stamped() {
        let e = full();
        let back: Event = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(back, e);
        let r = Recorded::stamp(e.clone(), 42);
        let text = serde_json::to_string(&r).unwrap();
        let back = parse_stored(&text).ok();
        assert_eq!(back.as_ref().map(Recorded::at_ms), Some(42));
        assert_eq!(back.as_ref().map(Recorded::event), Some(&e));
    }

    #[test]
    fn empty_fields_are_not_written() {
        let v = serde_json::to_value(minimal()).unwrap();
        let mut keys: Vec<&str> = v.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap();
        keys.sort_unstable();
        assert_eq!(keys, ["kind", "project", "seq", "who"]);
        assert_eq!(v["who"], serde_json::json!({"role": "program"}));
    }

    #[test]
    fn record_with_times_is_written_and_parsed_back() {
        let times = Times {
            queued_ms: Some(10),
            started_ms: None,
            finished_ms: 30,
        };
        let mut r = Recorded::stamp(full(), 30);
        r.times = Some(times.clone());
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["times"], serde_json::json!({"queued_ms": 10, "finished_ms": 30}));
        let back = parse_stored(&v.to_string()).unwrap();
        assert_eq!(back.times(), Some(&times));
        assert_eq!(back, r);
    }

    #[test]
    fn record_without_times_writes_no_times_key() {
        let v = serde_json::to_value(Recorded::stamp(minimal(), 5)).unwrap();
        assert!(v.get("times").is_none());
        let back = parse_stored(&v.to_string()).unwrap();
        assert_eq!(back.times(), None);
    }

    #[test]
    fn stored_times_with_unknown_field_are_not_read() {
        let mut v = serde_json::to_value(Recorded::stamp(minimal(), 5)).unwrap();
        v["times"] = serde_json::json!({"finished_ms": 5});
        assert!(parse_stored(&v.to_string()).is_ok());
        v["times"]["paused_ms"] = serde_json::json!(1);
        assert!(parse_stored(&v.to_string()).is_err());
    }

    #[test]
    fn input_event_with_times_is_rejected() {
        let mut v = serde_json::to_value(minimal()).unwrap();
        v["times"] = serde_json::json!({"finished_ms": 5});
        assert!(serde_json::from_value::<Event>(v).is_err());
    }

    #[test]
    fn time_cannot_be_set_from_outside() {
        let mut v = serde_json::to_value(minimal()).unwrap();
        v["at_ms"] = serde_json::json!(5);
        assert!(serde_json::from_value::<Event>(v).is_err());
    }
}
