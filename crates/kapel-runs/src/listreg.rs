//! Registry page address, publish time and list line of one dependency for the gate lists.

use crate::listdeps::{Dep, Eco};
use serde_json::Value;

/// The registry page that tells when the versions of the package were published.
pub fn registry_url(dep: &Dep) -> String {
    match dep.eco {
        Eco::Cargo => format!("https://crates.io/api/v1/crates/{}", dep.name),
        Eco::PyPi => format!("https://pypi.org/pypi/{}/json", dep.name),
        Eco::Npm => format!("https://registry.npmjs.org/{}", dep.name),
    }
}

/// Seconds since 1970 of an ISO 8601 time such as 2024-05-06T07:08:09.123+02:00.
fn iso_secs(text: &str) -> Option<u64> {
    let (date, time) = text.split_once(['T', ' '])?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let split = time.find(['Z', '+', '-']).unwrap_or(time.len());
    let (clock, zone) = time.split_at(split);
    let mut c = clock.split(':');
    let hour: i64 = c.next()?.parse().ok()?;
    let min: i64 = c.next()?.parse().ok()?;
    let sec: i64 = c.next()?.split('.').next()?.parse().ok()?;
    let offset = match zone.chars().next() {
        None | Some('Z') => 0,
        Some(sign) => {
            let (h, m) = zone.get(1..)?.split_once(':')?;
            let secs = h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60;
            if sign == '-' { -secs } else { secs }
        }
    };
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400 + hour * 3600 + min * 60 + sec - offset).ok()
}

/// The publish time of the exact version of the dependency in a registry reply.
pub fn published_secs(dep: &Dep, body: &str) -> Option<u64> {
    let json: Value = serde_json::from_str(body).ok()?;
    let text = match dep.eco {
        Eco::Npm => {
            // An unpublished version keeps its time but is no longer among the versions.
            json.get("versions")?.get(&dep.version)?;
            json.get("time")?.get(&dep.version)?.as_str()?
        }
        Eco::Cargo => json
            .get("versions")?
            .as_array()?
            .iter()
            .find(|v| v.get("num").and_then(Value::as_str) == Some(dep.version.as_str()))?
            .get("created_at")?
            .as_str()?,
        Eco::PyPi => json
            .get("releases")?
            .get(&dep.version)?
            .as_array()?
            .iter()
            .filter_map(|f| f.get("upload_time_iso_8601")?.as_str())
            .min()?,
    };
    iso_secs(text)
}

/// The list line package|version|published read by the dependency age check.
pub fn registry_line(dep: &Dep, secs: u64) -> String {
    format!("{}|{}|{secs}", dep.name, dep.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(eco: Eco, version: &str) -> Dep {
        Dep {
            eco,
            name: "serde".into(),
            version: version.into(),
        }
    }

    #[test]
    fn urls_per_registry() {
        assert_eq!(
            registry_url(&dep(Eco::Cargo, "1")),
            "https://crates.io/api/v1/crates/serde"
        );
        assert_eq!(registry_url(&dep(Eco::PyPi, "1")), "https://pypi.org/pypi/serde/json");
    }

    #[test]
    fn npm_time_of_a_version_that_is_still_listed() {
        let body = r#"{"versions":{"1.0.0":{}},
            "time":{"1.0.0":"1970-01-01T00:01:00.000Z","2.0.0":"1970-01-01T00:02:00.000Z"}}"#;
        assert_eq!(published_secs(&dep(Eco::Npm, "1.0.0"), body), Some(60));
        assert_eq!(published_secs(&dep(Eco::Npm, "2.0.0"), body), None);
        assert_eq!(registry_url(&dep(Eco::Npm, "1")), "https://registry.npmjs.org/serde");
    }

    #[test]
    fn iso_times() {
        assert_eq!(iso_secs("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(iso_secs("2024-03-01T00:00:00.5Z"), Some(1_709_251_200));
        assert_eq!(iso_secs("2024-03-01T02:00:00.123456+02:00"), Some(1_709_251_200));
        assert_eq!(iso_secs("2024-02-29T19:00:00-05:00"), Some(1_709_251_200));
        assert_eq!(iso_secs("garbage"), None);
    }

    #[test]
    fn cargo_version_found_or_absent() {
        let body = r#"{"versions":[{"num":"1.0.1","created_at":"2024-03-01T00:00:00+00:00"},
            {"num":"1.0.0","created_at":"1970-01-01T00:01:00.000000+00:00"}]}"#;
        assert_eq!(published_secs(&dep(Eco::Cargo, "1.0.0"), body), Some(60));
        assert_eq!(published_secs(&dep(Eco::Cargo, "1.0.1"), body), Some(1_709_251_200));
        assert_eq!(published_secs(&dep(Eco::Cargo, "2.0.0"), body), None);
        assert_eq!(published_secs(&dep(Eco::Cargo, "1.0.0"), "not json"), None);
    }

    #[test]
    fn pypi_earliest_file_and_line() {
        let body = r#"{"releases":{"1.0":[
            {"upload_time_iso_8601":"1970-01-01T00:02:00.5Z"},
            {"upload_time_iso_8601":"1970-01-01T00:01:00.5Z"}],"2.0":[]}}"#;
        let found = dep(Eco::PyPi, "1.0");
        assert_eq!(published_secs(&found, body), Some(60));
        assert_eq!(published_secs(&dep(Eco::PyPi, "2.0"), body), None);
        assert_eq!(published_secs(&dep(Eco::PyPi, "3.0"), body), None);
        assert_eq!(registry_line(&found, 60), "serde|1.0|60");
    }
}
