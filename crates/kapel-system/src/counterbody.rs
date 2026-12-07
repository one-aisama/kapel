//! The TOML body of a system counter part: what it counts, over which window, and what follows (R-090).

use std::collections::BTreeMap;

use kapel_env::counter::Counter;
use serde::Deserialize;

/// A parsed counter body.
#[derive(Debug)]
pub struct CounterBody {
    /// Holds the threshold and the action.
    pub counter: Counter,
    /// The journal event kind that is counted.
    pub event: String,
    /// Event data keys and the string values they must have.
    pub filter: BTreeMap<String, String>,
    /// 0 means the whole journal.
    pub window_days: u32,
}

/// Reads the body of the counter part `id`; the error is the reason of the refusal.
pub fn parse(id: &str, body: &str) -> Result<CounterBody, String> {
    #[derive(Deserialize)]
    struct Raw {
        threshold: u32,
        action: Option<String>,
        event: String,
        #[serde(default)]
        filter: BTreeMap<String, String>,
        window_days: u32,
    }
    let raw: Raw = toml::from_str(body).map_err(|e| e.message().to_string())?;
    let counter = Counter::new(id, raw.threshold, raw.action.as_deref()).map_err(|e| e.to_string())?;
    if raw.event.trim().is_empty() {
        return Err("counter has no event to count".into());
    }
    Ok(CounterBody {
        counter,
        event: raw.event,
        filter: raw.filter,
        window_days: raw.window_days,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_without_event_or_window_is_refused() {
        let reason = |body: &str| parse("c", body).err().unwrap_or_default();
        let base = "threshold = 3\naction = \"cut\"\n";
        assert_eq!(reason(&format!("{base}window_days = 7")), "missing field `event`");
        assert_eq!(
            reason(&format!("{base}event = \"gate\"")),
            "missing field `window_days`"
        );
        let blank = format!("{base}event = \" \"\nwindow_days = 7");
        assert_eq!(reason(&blank), "counter has no event to count");
    }

    #[test]
    fn a_full_body_with_a_filter_is_read() -> Result<(), String> {
        let text = "threshold = 3\naction = \"cut\"\nevent = \"gate\"\nwindow_days = 0\n[filter]\nresult = \"red\"";
        let body = parse("c", text)?;
        assert_eq!(
            (body.counter.threshold(), body.event.as_str(), body.window_days),
            (3, "gate", 0)
        );
        assert_eq!(body.filter, BTreeMap::from([("result".into(), "red".into())]));
        Ok(())
    }
}
