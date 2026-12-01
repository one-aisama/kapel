//! The usage percent assumed by the local config of a run (R-039).

const ASSUMED_KEY: &str = "usage_assumed_percent";

/// The `usage_assumed_percent` key of the local config text; other keys are ignored, a bad value is an error.
pub fn assumed_percent(config_text: &str) -> Result<Option<u32>, String> {
    let table: toml::Table = toml::from_str(config_text).map_err(|e| format!("cannot read the local config: {e}"))?;
    let Some(value) = table.get(ASSUMED_KEY) else {
        return Ok(None);
    };
    value
        .as_integer()
        .and_then(|number| u32::try_from(number).ok())
        .filter(|percent| *percent <= 100)
        .map(Some)
        .ok_or_else(|| format!("{ASSUMED_KEY} must be an integer from 0 to 100"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_key_absent_or_in_range() {
        assert_eq!(assumed_percent(""), Ok(None));
        assert_eq!(assumed_percent("limiter = \"x\""), Ok(None));
        assert_eq!(assumed_percent("usage_assumed_percent = 0\nother = true"), Ok(Some(0)));
        assert_eq!(assumed_percent("usage_assumed_percent = 100"), Ok(Some(100)));
    }

    #[test]
    fn config_bad_value_or_toml_is_an_error() {
        for bad in ["-1", "101", "4294967296", "50.0", "\"50\"", "true", ""] {
            assert!(
                assumed_percent(&format!("usage_assumed_percent = {bad}")).is_err(),
                "{bad}"
            );
        }
        assert!(assumed_percent("not toml [").is_err());
    }
}
