//! Advisory request and reply of the OSV service for the gate lists.

use crate::listdeps::{Dep, Eco};
use serde_json::{Value, json};

/// The batch query body of the OSV service for the given dependencies.
pub fn osv_query_body(deps: &[Dep]) -> String {
    let queries: Vec<Value> = deps
        .iter()
        .map(|dep| {
            let ecosystem = match dep.eco {
                Eco::Cargo => "crates.io",
                Eco::PyPi => "PyPI",
                Eco::Npm => "npm",
            };
            json!({
                "package": {"name": dep.name, "ecosystem": ecosystem},
                "version": dep.version,
            })
        })
        .collect();
    json!({ "queries": queries }).to_string()
}

/// Vulnerability ids per query of a batch reply; None when the reply does not fit `count` queries.
pub fn osv_ids(reply_text: &str, count: usize) -> Option<Vec<Vec<String>>> {
    let reply: Value = serde_json::from_str(reply_text).ok()?;
    let results = reply.get("results")?.as_array()?;
    if results.len() != count {
        return None;
    }
    results
        .iter()
        .map(|result| match result.get("vulns") {
            None => Some(Vec::new()),
            Some(vulns) => vulns
                .as_array()?
                .iter()
                .map(|vuln| vuln.get("id")?.as_str().map(str::to_string))
                .collect(),
        })
        .collect()
}

/// Severity of a vulnerability record: critical, high, medium or low; absent means high.
pub fn osv_severity(vuln_json: &str) -> String {
    let stated = serde_json::from_str::<Value>(vuln_json)
        .ok()
        .and_then(|vuln| vuln["database_specific"]["severity"].as_str().map(str::to_lowercase));
    match stated.as_deref() {
        Some("critical") => "critical",
        Some("medium" | "moderate") => "medium",
        Some("low") => "low",
        _ => "high",
    }
    .to_string()
}

/// Lines package|version|severity|id; ids and severities hold one list per dependency.
pub fn advisory_lines(deps: &[Dep], ids: &[Vec<String>], severities: &[Vec<String>]) -> String {
    let mut text = String::new();
    for (index, dep) in deps.iter().enumerate() {
        let found = ids.get(index).into_iter().flatten();
        let levels = severities.get(index).into_iter().flatten();
        for (id, severity) in found.zip(levels) {
            text.push_str(&format!("{}|{}|{}|{}\n", dep.name, dep.version, severity, id));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(eco: Eco, name: &str, version: &str) -> Dep {
        Dep {
            eco,
            name: name.into(),
            version: version.into(),
        }
    }

    #[test]
    fn query_body_names_ecosystems() {
        let body = osv_query_body(&[
            dep(Eco::Cargo, "serde", "1.0.1"),
            dep(Eco::PyPi, "flask", "2.0"),
            dep(Eco::Npm, "left-pad", "1.3.0"),
        ]);
        let value: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(value["queries"][0]["package"]["ecosystem"], "crates.io");
        assert_eq!(value["queries"][1]["package"]["ecosystem"], "PyPI");
        assert_eq!(value["queries"][1]["version"], "2.0");
        assert_eq!(value["queries"][2]["package"]["ecosystem"], "npm");
    }

    #[test]
    fn ids_per_query() {
        let reply = r#"{"results":[{},{"vulns":[{"id":"RUSTSEC-1"},{"id":"GHSA-2"}]}]}"#;
        let ids = osv_ids(reply, 2).unwrap();
        assert_eq!(ids, vec![vec![], vec!["RUSTSEC-1".to_string(), "GHSA-2".to_string()]]);
        assert_eq!(osv_ids(reply, 3), None);
        assert_eq!(osv_ids("not json", 1), None);
    }

    #[test]
    fn severity_levels() {
        let sample = |level: &str| format!(r#"{{"database_specific":{{"severity":"{level}"}}}}"#);
        assert_eq!(osv_severity(&sample("CRITICAL")), "critical");
        assert_eq!(osv_severity(&sample("MODERATE")), "medium");
        assert_eq!(osv_severity(&sample("LOW")), "low");
        assert_eq!(osv_severity(r#"{"id":"X"}"#), "high");
    }

    #[test]
    fn lines_format() {
        let deps = [dep(Eco::Cargo, "serde", "1.0.1"), dep(Eco::Cargo, "log", "0.4")];
        let ids = vec![vec!["RUSTSEC-1".to_string()], vec![]];
        let severities = vec![vec!["high".to_string()], vec![]];
        assert_eq!(advisory_lines(&deps, &ids, &severities), "serde|1.0.1|high|RUSTSEC-1\n");
    }
}
