//! The content of the default system (R-155): its settings, norms and rules, read from templates/default-system.

use kapel_env::class::{Class, Element, ElementKind, Topic};

/// Settings: name, class, declaration text.
const SETTINGS: &[(&str, Class, &str)] = &[
    (
        "req_characteristics",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/req_characteristics.toml"),
    ),
    (
        "req_wording_language",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/req_wording_language.toml"),
    ),
    (
        "req_traceability",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/req_traceability.toml"),
    ),
    (
        "weakening_check",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/weakening_check.toml"),
    ),
    (
        "safety_nets",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/safety_nets.toml"),
    ),
    (
        "mutants",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/mutants.toml"),
    ),
    (
        "flaky_quarantine",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/flaky_quarantine.toml"),
    ),
    (
        "review_tests_question",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/review_tests_question.toml"),
    ),
    (
        "ui_accessibility",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/ui_accessibility.toml"),
    ),
    (
        "dependency_audit",
        Class::Security,
        include_str!("../../../templates/default-system/settings/dependency_audit.toml"),
    ),
    (
        "new_dependency_min_age_days",
        Class::Security,
        include_str!("../../../templates/default-system/settings/new_dependency_min_age_days.toml"),
    ),
    (
        "secret_search",
        Class::Security,
        include_str!("../../../templates/default-system/settings/secret_search.toml"),
    ),
    (
        "review_security_questions",
        Class::Security,
        include_str!("../../../templates/default-system/settings/review_security_questions.toml"),
    ),
    (
        "static_analysis",
        Class::Security,
        include_str!("../../../templates/default-system/settings/static_analysis.toml"),
    ),
    (
        "asvs_level",
        Class::Security,
        include_str!("../../../templates/default-system/settings/asvs_level.toml"),
    ),
    (
        "personal_data",
        Class::Security,
        include_str!("../../../templates/default-system/settings/personal_data.toml"),
    ),
    (
        "llm_app",
        Class::Security,
        include_str!("../../../templates/default-system/settings/llm_app.toml"),
    ),
    (
        "licence_check",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/licence_check.toml"),
    ),
    (
        "version_rule",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/version_rule.toml"),
    ),
    (
        "changelog",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/changelog.toml"),
    ),
    (
        "commit_trailers",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/commit_trailers.toml"),
    ),
    (
        "release_files",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/release_files.toml"),
    ),
    (
        "locked_build",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/locked_build.toml"),
    ),
    (
        "telemetry_skeleton",
        Class::Quality,
        include_str!("../../../templates/default-system/settings/telemetry_skeleton.toml"),
    ),
];

/// Norms: name, norm text.
const NORMS: &[(&str, &str)] = &[
    (
        "iso-iec-25010",
        include_str!("../../../templates/default-system/norms/iso-iec-25010.toml"),
    ),
    (
        "iso-iec-29148",
        include_str!("../../../templates/default-system/norms/iso-iec-29148.toml"),
    ),
    (
        "kapel-gate-integrity",
        include_str!("../../../templates/default-system/norms/kapel-gate-integrity.toml"),
    ),
    (
        "petrovic-mutants",
        include_str!("../../../templates/default-system/norms/petrovic-mutants.toml"),
    ),
    (
        "se-at-google",
        include_str!("../../../templates/default-system/norms/se-at-google.toml"),
    ),
    (
        "iso-iec-29119-4",
        include_str!("../../../templates/default-system/norms/iso-iec-29119-4.toml"),
    ),
    (
        "wcag",
        include_str!("../../../templates/default-system/norms/wcag.toml"),
    ),
    (
        "nist-sp-800-218",
        include_str!("../../../templates/default-system/norms/nist-sp-800-218.toml"),
    ),
    (
        "owasp-asvs",
        include_str!("../../../templates/default-system/norms/owasp-asvs.toml"),
    ),
    (
        "personal-data",
        include_str!("../../../templates/default-system/norms/personal-data.toml"),
    ),
    (
        "owasp-llm",
        include_str!("../../../templates/default-system/norms/owasp-llm.toml"),
    ),
    (
        "prompt-injection",
        include_str!("../../../templates/default-system/norms/prompt-injection.toml"),
    ),
    (
        "spdx",
        include_str!("../../../templates/default-system/norms/spdx.toml"),
    ),
    (
        "semver",
        include_str!("../../../templates/default-system/norms/semver.toml"),
    ),
    (
        "keep-a-changelog",
        include_str!("../../../templates/default-system/norms/keep-a-changelog.toml"),
    ),
    (
        "conventional-commits",
        include_str!("../../../templates/default-system/norms/conventional-commits.toml"),
    ),
    (
        "slsa-sbom",
        include_str!("../../../templates/default-system/norms/slsa-sbom.toml"),
    ),
    (
        "reproducible-build",
        include_str!("../../../templates/default-system/norms/reproducible-build.toml"),
    ),
    (
        "opentelemetry",
        include_str!("../../../templates/default-system/norms/opentelemetry.toml"),
    ),
    (
        "dora",
        include_str!("../../../templates/default-system/norms/dora.toml"),
    ),
    (
        "decision-records",
        include_str!("../../../templates/default-system/norms/decision-records.toml"),
    ),
    (
        "iso-iec-25010-performance",
        include_str!("../../../templates/default-system/norms/iso-iec-25010-performance.toml"),
    ),
];

/// Rules: id, class, text.
const RULES: &[(&str, Class, &str)] = &[
    (
        "data-not-instructions",
        Class::Security,
        include_str!("../../../templates/default-system/rules/data-not-instructions.txt"),
    ),
    (
        "decision-record-template",
        Class::Quality,
        include_str!("../../../templates/default-system/rules/decision-record-template.txt"),
    ),
    (
        "performance-requirement-sample",
        Class::Quality,
        include_str!("../../../templates/default-system/rules/performance-requirement-sample.txt"),
    ),
    (
        "question-tests",
        Class::Quality,
        include_str!("../../../templates/default-system/rules/question-tests.txt"),
    ),
    (
        "question-security-rule",
        Class::Quality,
        include_str!("../../../templates/default-system/rules/question-security-rule.txt"),
    ),
    (
        "question-security-behaviour",
        Class::Quality,
        include_str!("../../../templates/default-system/rules/question-security-behaviour.txt"),
    ),
];

/// Checks: id, class, step, body. A check that runs at two steps has two entries sharing one file.
const CHECKS: &[(&str, Class, &str, &str)] = &[
    (
        "secret-search-skeleton",
        Class::Security,
        "skeleton",
        include_str!("../../../templates/default-system/checks/secret_search.sh"),
    ),
    (
        "secret-search-gate",
        Class::Security,
        "gate",
        include_str!("../../../templates/default-system/checks/secret_search.sh"),
    ),
    (
        "dependency-audit-skeleton",
        Class::Security,
        "skeleton",
        include_str!("../../../templates/default-system/checks/dependency_audit.sh"),
    ),
    (
        "dependency-audit-gate",
        Class::Security,
        "gate",
        include_str!("../../../templates/default-system/checks/dependency_audit.sh"),
    ),
    (
        "dependency-age-skeleton",
        Class::Security,
        "skeleton",
        include_str!("../../../templates/default-system/checks/dependency_age.sh"),
    ),
    (
        "dependency-age-gate",
        Class::Security,
        "gate",
        include_str!("../../../templates/default-system/checks/dependency_age.sh"),
    ),
    (
        "static-analysis-gate",
        Class::Security,
        "gate",
        include_str!("../../../templates/default-system/checks/static_analysis.sh"),
    ),
];

/// Checks that carry their own scope lines: name, text. Each is a quality check with the id `check-<name>`.
const OWN_CHECKS: &[(&str, &str)] = &[
    (
        "ui_accessibility",
        include_str!("../../../templates/default-system/checks/ui_accessibility.sh"),
    ),
    (
        "ui_accessibility_declared",
        include_str!("../../../templates/default-system/checks/ui_accessibility_declared.sh"),
    ),
];

/// Signs of a language: name, text.
const SIGNS: &[(&str, &str)] = &[
    (
        "rust",
        include_str!("../../../templates/default-system/signs/rust.toml"),
    ),
    (
        "typescript",
        include_str!("../../../templates/default-system/signs/typescript.toml"),
    ),
    (
        "python",
        include_str!("../../../templates/default-system/signs/python.toml"),
    ),
];

fn element(id: String, kind: ElementKind, class: Class, text: &str) -> Element {
    Element {
        id,
        kind,
        class,
        topic: Topic::Other,
        enabled: true,
        text: text.to_string(),
    }
}

/// The elements of the default system: its settings, its checks, then its norms, then its rules.
pub fn elements() -> Vec<Element> {
    let settings = SETTINGS
        .iter()
        .map(|(name, class, text)| element(name.to_string(), ElementKind::Setting, *class, text));
    let norms = NORMS
        .iter()
        .map(|(name, text)| element(format!("norm-{name}"), ElementKind::Norm, Class::Quality, text));
    let rules = RULES
        .iter()
        .map(|(id, class, text)| element(id.to_string(), ElementKind::Rule, *class, text));
    let checks = CHECKS.iter().map(|(id, class, step, body)| {
        let text = format!("#!/bin/bash\n#kapel step: {step}\n{body}");
        element(id.to_string(), ElementKind::Check, *class, &text)
    });
    let own = OWN_CHECKS
        .iter()
        .map(|(name, text)| element(format!("check-{name}"), ElementKind::Check, Class::Quality, text));
    let signs = SIGNS
        .iter()
        .map(|(name, text)| element(format!("signs-{name}"), ElementKind::Signs, Class::Quality, text));
    settings
        .chain(checks)
        .chain(own)
        .chain(signs)
        .chain(norms)
        .chain(rules)
        .chain(crate::defaultreq::elements())
        .chain(crate::defaultrel::elements())
        .chain(crate::defaultdata::elements())
        .chain(crate::defaultlicence::elements())
        .chain(crate::defaulttelemetry::elements())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kapel_env::checkscope::{Step, read_scope};
    use kapel_env::declared::{Declaration, Fact, Value, parse_declaration};

    #[test]
    fn setting_ids_equal_their_declared_names() -> Result<(), String> {
        for e in elements().iter().filter(|e| e.kind == ElementKind::Setting) {
            let declared = parse_declaration(&e.text).map_err(|x| format!("{}: {x:?}", e.id))?;
            assert_eq!(declared.name, e.id);
        }
        Ok(())
    }

    fn declared(name: &str) -> Result<Declaration, String> {
        let found = elements().into_iter().find(|e| e.id == name);
        let element = found.ok_or_else(|| format!("{name} is missing"))?;
        parse_declaration(&element.text).map_err(|x| format!("{name}: {x:?}"))
    }

    #[test]
    fn the_requirements_settings_parse_with_their_norms() -> Result<(), String> {
        let language = declared("req_wording_language")?;
        assert_eq!(language.group, "requirements");
        assert_eq!(language.default, Value::Words(vec!["project".into()]));
        assert_eq!(language.clause.as_deref(), Some("5.2.7"));
        let trace = declared("req_traceability")?;
        assert_eq!(trace.norm.as_deref(), Some("iso-iec-29148"));
        assert_eq!(trace.clause.as_deref(), Some("6.5.2"));
        Ok(())
    }

    #[test]
    fn traceability_is_a_gate_for_a_new_project_and_a_report_for_an_existing_one() -> Result<(), String> {
        let trace = declared("req_traceability")?;
        let text = |v: &str| Value::Text(v.into());
        assert_eq!(trace.default_for(&[Fact::New]).0, &text("gate"));
        assert_eq!(trace.default_for(&[Fact::Existing]).0, &text("report"));
        Ok(())
    }

    #[test]
    fn the_tests_settings_parse_and_carry_their_defaults() -> Result<(), String> {
        let expected = [
            ("weakening_check", "on", "kapel-gate-integrity"),
            ("safety_nets", "on", "kapel-gate-integrity"),
            ("mutants", "sensitive_paths", "petrovic-mutants"),
            ("flaky_quarantine", "on", "se-at-google"),
            ("review_tests_question", "on", "iso-iec-29119-4"),
            ("ui_accessibility", "check", "wcag"),
        ];
        for (name, default, norm) in expected {
            let d = declared(name)?;
            assert_eq!(d.group, "tests");
            assert_eq!(d.default, Value::Text(default.into()));
            assert_eq!(d.norm.as_deref(), Some(norm));
            assert!(!d.reason.is_empty());
        }
        Ok(())
    }

    #[test]
    fn the_security_settings_parse_are_security_and_carry_their_defaults() -> Result<(), String> {
        let expected = [
            ("dependency_audit", "high", "PW.4.4"),
            ("secret_search", "on", "PW.5.1"),
            ("review_security_questions", "on", "PW.7.2"),
            ("static_analysis", "on", "PW.7.2"),
        ];
        for (name, default, clause) in expected {
            let d = declared(name)?;
            assert_eq!(d.group, "security");
            assert_eq!(d.default, Value::Text(default.into()));
            assert_eq!(d.norm.as_deref(), Some("nist-sp-800-218"));
            assert_eq!(d.clause.as_deref(), Some(clause));
            assert!(!d.reason.is_empty());
            let class = elements().into_iter().find(|e| e.id == name).map(|e| e.class);
            assert_eq!(class, Some(Class::Security));
        }
        Ok(())
    }

    #[test]
    fn the_minimum_age_of_a_new_dependency_is_a_number_of_days() -> Result<(), String> {
        let d = declared("new_dependency_min_age_days")?;
        assert_eq!((d.group.as_str(), d.default), ("security", Value::Number(7.0)));
        assert!(d.norm.is_none() && !d.reason.is_empty());
        let class = elements()
            .into_iter()
            .find(|e| e.id == "new_dependency_min_age_days")
            .map(|e| e.class);
        assert_eq!(class, Some(Class::Security));
        Ok(())
    }

    #[test]
    fn every_check_reads_with_its_step_and_setting() -> Result<(), String> {
        let checks: Vec<_> = elements()
            .into_iter()
            .filter(|e| e.kind == ElementKind::Check && e.class == Class::Security)
            .collect();
        assert_eq!(checks.len(), CHECKS.len());
        for (e, (_, _, step, _)) in checks.iter().zip(CHECKS) {
            let scope = read_scope(&e.text).map_err(|x| format!("{}: {x}", e.id))?;
            let want = if *step == "skeleton" {
                Step::Skeleton
            } else {
                Step::Gate
            };
            assert_eq!(scope.step, want, "{}", e.id);
            let setting = if e.id.starts_with("secret") {
                "secret_search"
            } else if e.id.starts_with("static") {
                "static_analysis"
            } else {
                "dependency_audit"
            };
            assert_eq!(scope.setting.as_deref(), Some(setting));
            assert_eq!(e.class, Class::Security);
        }
        Ok(())
    }

    #[cfg(unix)]
    fn search(name: &str, content: &str) -> Result<(i32, String), String> {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("kapel-secret-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let script = dir.join("check.sh");
        std::fs::write(&script, CHECKS[0].3).map_err(|x| x.to_string())?;
        std::fs::write(dir.join("a.txt"), content).map_err(|x| x.to_string())?;
        let git = |args: &[&str]| Command::new("git").args(args).current_dir(&dir).output();
        git(&["init", "-q"]).map_err(|x| x.to_string())?;
        git(&["add", "a.txt"]).map_err(|x| x.to_string())?;
        let out = Command::new("bash")
            .arg(&script)
            .current_dir(&dir)
            .output()
            .map_err(|x| x.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        ))
    }

    #[cfg(unix)]
    #[test]
    fn the_secret_search_names_the_place_and_never_the_value() -> Result<(), String> {
        let value = "AKIAABCDEFGHIJKLMNOP";
        let (code, out) = search("hit", &format!("clean\nkey = {value}\n"))?;
        assert_eq!(code, 1);
        assert!(out.contains("finding: a.txt:2 | possible secret"), "{out}");
        assert!(!out.contains(value));
        let header = ["-----BEGIN", " OPENSSH", " PRIVATE KEY-----\n"].concat();
        assert_eq!(search("openssh", &header)?.0, 1);
        assert_eq!(
            search("lower", "akiaabcdefghijklmnop GHP_abcdefghijklmnopqrstu\n")?.0,
            0
        );
        let (code, out) = search("clean", "nothing here\n")?;
        assert_eq!((code, out.as_str()), (0, ""));
        let (code, _) = search("allowed", &format!("key = {value} # kapel-allow-secret\n"))?;
        assert_eq!(code, 0);
        Ok(())
    }

    #[cfg(unix)]
    const UV_LOCK: &str = "[[package]]\nname = \"app\"\nversion = \"0.1.0\"\nsource = { virtual = \".\" }\n\n[[package]]\nname = \"flask\"\nversion = \"2.0.1\"\nsource = { registry = \"https://pypi.org/simple\" }\n";

    #[cfg(unix)]
    const OLD_LOCK: &str = "{\n  \"lockfileVersion\": 1,\n  \"dependencies\": {\n    \"tiny\": {\n      \"version\": \"0.2.0\"\n    }\n  }\n}\n";

    #[cfg(unix)]
    const OLD_NOTE: &str =
        "note: ./package-lock.json has no list of node_modules entries, its packages were not checked\n";

    #[cfg(unix)]
    const MISSING: &str = "missing-tool: nothing-to-analyse-dependencies\n";

    #[cfg(unix)]
    const UNLOCKED: &str = "note: unlocked: versions as prepared by the gate\n";

    #[cfg(unix)]
    fn audit(name: &str, file: &str, content: &str, list: Option<&str>, level: &str) -> Result<(i32, String), String> {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("kapel-audit-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let script = dir.join("check.sh");
        std::fs::write(&script, CHECKS[2].3).map_err(|x| x.to_string())?;
        std::fs::write(dir.join(file), content).map_err(|x| x.to_string())?;
        if name.starts_with("git") {
            let git = |args: &[&str]| Command::new("git").args(args).current_dir(&dir).output();
            git(&["init", "-q"]).map_err(|x| x.to_string())?;
            if name == "git-kept" {
                git(&["add", file]).map_err(|x| x.to_string())?;
            }
        }
        if name.starts_with("beside") {
            std::fs::write(dir.join("setup.py"), "raise SystemExit(1)\n").map_err(|x| x.to_string())?;
        }
        let advisories = dir.join(if list == Some("<missing>") {
            "absent.txt"
        } else {
            "advisories.txt"
        });
        if list != Some("<missing>") {
            std::fs::write(&advisories, list.unwrap_or("")).map_err(|x| x.to_string())?;
        }
        let mut command = Command::new("bash");
        command
            .arg(&script)
            .current_dir(&dir)
            .env("KAPEL_TOOL_REPORT", dir.join("report"))
            .env("KAPEL_SETTING_DEPENDENCY_AUDIT", level);
        match list {
            Some(_) => command.env("KAPEL_ADVISORY_LIST", &advisories),
            None => command.env_remove("KAPEL_ADVISORY_LIST"),
        };
        let out = command.output().map_err(|x| x.to_string())?;
        let report = std::fs::read_to_string(dir.join("report")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned() + &report,
        ))
    }

    #[cfg(unix)]
    #[test]
    fn the_dependency_audit_refuses_by_level_and_never_runs_blind() -> Result<(), String> {
        let lock = "[[package]]\nname = \"serde\"\nversion = \"1.0.1\"\n\n[[package]]\nname = \"tiny\"\nversion = \"0.2.0\"\nsource = \"registry+x\"\n";
        let high = Some("tiny|0.2.0|high|TEST-1\n");
        let (code, out) = audit("high", "Cargo.lock", lock, high, "high")?;
        assert_eq!(code, 1);
        assert!(
            out.contains("finding: ./Cargo.lock:6 | tiny 0.2.0 is in advisory TEST-1"),
            "{out}"
        );
        let low = Some("tiny|*|low|TEST-2\ntiny|9.9.9|critical|TEST-3\n");
        assert_eq!(audit("low-high", "Cargo.lock", lock, low, "high")?.0, 0);
        assert_eq!(audit("low-any", "Cargo.lock", lock, low, "any")?.0, 1);
        let (code, out) = audit("unset", "Cargo.lock", lock, None, "high")?;
        let note = "note: dependency audit not run: no advisory list prepared";
        assert_eq!((code, out), (69, format!("{note}\nmissing-tool: advisory-list\n")));
        let own = "[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n";
        let local_only = audit("local-only", "Cargo.lock", own, None, "high")?;
        assert_eq!(local_only, (0, "note: 0 packages checked\n".to_string()));
        let (code, out) = audit("unreadable", "Cargo.lock", lock, Some("<missing>"), "high")?;
        assert_eq!((code, out.trim()), (1, "finding: - | advisory list unreadable"));
        let (code, out) = audit(
            "pip",
            "requirements-dev.txt",
            "# x\nflask==2.0.1\n",
            Some("flask|2.0.1|critical|TEST-4\n"),
            "high",
        )?;
        assert_eq!(code, 1);
        assert!(
            out.contains("requirements-dev.txt:2 | flask 2.0.1 is in advisory TEST-4"),
            "{out}"
        );
        let bare = Some("tiny|0.2.0|high|TEST-1");
        assert_eq!(audit("no-newline", "Cargo.lock", lock, bare, "high")?.0, 1);
        let crlf = "flask==2.0.1\r\n";
        let list = Some("flask|2.0.1|critical|TEST-4\n");
        assert_eq!(audit("crlf", "requirements.txt", crlf, list, "high")?.0, 1);
        let (code, out) = audit("uv", "uv.lock", UV_LOCK, list, "high")?;
        assert_eq!(code, 1);
        assert!(out.contains("finding: ./uv.lock:7 | flask 2.0.1 is in"), "{out}");
        let own = Some("app|*|critical|TEST-5\n");
        assert_eq!(audit("uv-own", "uv.lock", UV_LOCK, own, "high")?.0, 0);
        assert_eq!(audit("uv-unset", "uv.lock", UV_LOCK, None, "high")?.0, 69);
        let npm = "{\n  \"packages\": {\n    \"\": {\n      \"version\": \"1.0.0\"\n    },\n    \"node_modules/own\": {\n      \"version\": \"1.0.0\",\n      \"link\": true\n    },\n    \"node_modules/a/node_modules/@s/b\": {\n      \"version\": \"2.0.0\",\n      \"dependencies\": {\n        \"version\": \"^9\"\n      }\n    }\n  },\n  \"lockfileVersion\": 3\n}\n";
        let list = Some("own|*|critical|TEST-6\n@s/b|2.0.0|high|TEST-7\n");
        let (code, out) = audit("npm", "package-lock.json", npm, list, "high")?;
        let want = "finding: ./package-lock.json:10 | @s/b 2.0.0 is in advisory TEST-7\n";
        assert_eq!((code, out.as_str()), (1, want));
        assert_eq!(audit("npm-unset", "package-lock.json", npm, None, "high")?.0, 69);
        let tabbed = npm.replace("  ", "\t");
        let (code, out) = audit("npm-tabs", "package-lock.json", &tabbed, list, "high")?;
        assert_eq!((code, out.as_str()), (1, want));
        let blind = (69, format!("{OLD_NOTE}missing-tool: nothing-to-analyse-dependencies\n"));
        let minified = "{\"lockfileVersion\":3,\"packages\":{\"node_modules/tiny\":{\"version\":\"0.2.0\"}}}";
        for (name, content) in [("v1", OLD_LOCK), ("minified", minified)] {
            assert_eq!(audit(name, "package-lock.json", content, list, "high")?, blind);
            let unset = format!("{name}-unset");
            assert_eq!(audit(&unset, "package-lock.json", content, None, "high")?, blind);
        }
        Ok(())
    }

    #[cfg(unix)]
    fn age(name: &str, list: Option<&str>, days: Option<&str>) -> Result<(i32, String), String> {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("kapel-age-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let script = dir.join("check.sh");
        std::fs::write(&script, CHECKS[4].3).map_err(|x| x.to_string())?;
        let lock = "[[package]]\nname = \"old\"\nversion = \"1.0.0\"\nsource = \"registry+x\"\n\n[[package]]\nname = \"fresh\"\nversion = \"2.0.0\"\nsource = \"registry+x\"\n\n[[package]]\nname = \"gone\"\nversion = \"3.0.0\"\nsource = \"registry+x\"\n\n[[package]]\nname = \"mine\"\nversion = \"0.1.0\"\n";
        std::fs::write(dir.join("Cargo.lock"), lock).map_err(|x| x.to_string())?;
        if name.starts_with("git") {
            let git = |args: &[&str]| Command::new("git").args(args).current_dir(&dir).output();
            git(&["init", "-q"]).map_err(|x| x.to_string())?;
            if name == "git-kept" {
                git(&["add", "Cargo.lock"]).map_err(|x| x.to_string())?;
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|x| x.to_string())?
            .as_secs();
        let registry = dir.join("registry.txt");
        let text = format!("old|1.0.0|{}\nfresh|2.0.0|{}\n", now - 90 * 86400, now - 3 * 86400);
        std::fs::write(&registry, text).map_err(|x| x.to_string())?;
        let mut command = Command::new("bash");
        command
            .arg(&script)
            .current_dir(&dir)
            .env("KAPEL_TOOL_REPORT", dir.join("report"))
            .env_remove("KAPEL_REGISTRY_LIST_KEPT");
        if list == Some("<kept>") {
            command.env("KAPEL_REGISTRY_LIST_KEPT", "1");
        }
        if list == Some("<none>") {
            std::fs::write(dir.join("Cargo.lock"), "[[package]]\nname = \"mine\"\n").map_err(|x| x.to_string())?;
        }
        if list == Some("<bare>") {
            std::fs::remove_file(dir.join("Cargo.lock")).map_err(|x| x.to_string())?;
        }
        if list == Some("<manifest>") {
            std::fs::remove_file(dir.join("Cargo.lock")).map_err(|x| x.to_string())?;
            let manifest = "[dependency-groups]\ndev = [\"pytest\"]\n";
            std::fs::write(dir.join("pyproject.toml"), manifest).map_err(|x| x.to_string())?;
        }
        if list.is_some_and(|l| l.starts_with("<setup")) {
            std::fs::remove_file(dir.join("Cargo.lock")).map_err(|x| x.to_string())?;
            std::fs::write(dir.join("setup.py"), "raise SystemExit(1)\n").map_err(|x| x.to_string())?;
        }
        if list == Some("<setup-cfg>") {
            let cfg = "[options]\ninstall_requires =\n    flask>=2\n    # x\n\n    uvicorn[standard]\npython_requires = >=3\n";
            std::fs::write(dir.join("setup.cfg"), cfg).map_err(|x| x.to_string())?;
        }
        if list == Some("<uv>") {
            std::fs::remove_file(dir.join("Cargo.lock")).map_err(|x| x.to_string())?;
            std::fs::write(dir.join("uv.lock"), UV_LOCK).map_err(|x| x.to_string())?;
        }
        if list.is_some_and(|l| l.starts_with("<npm")) {
            std::fs::remove_file(dir.join("Cargo.lock")).map_err(|x| x.to_string())?;
            let npm = "{\n  \"packages\": {\n    \"node_modules/old\": {\n      \"version\": \"1.0.0\"\n    },\n    \"node_modules/fresh\": {\n      \"version\": \"2.0.0\"\n    },\n    \"node_modules/forked\": {\n      \"version\": \"1.0.0\",\n      \"resolved\": \"git+ssh://example.org/x\"\n    }\n  },\n  \"lockfileVersion\": 2\n}\n";
            std::fs::write(dir.join("package-lock.json"), npm).map_err(|x| x.to_string())?;
        }
        if list.is_some_and(|l| l.starts_with("<old-lock")) {
            std::fs::write(dir.join("package-lock.json"), OLD_LOCK).map_err(|x| x.to_string())?;
        }
        if list == Some("<old-lock-only>") {
            std::fs::remove_file(dir.join("Cargo.lock")).map_err(|x| x.to_string())?;
        }
        match list {
            Some("<missing>") => command.env("KAPEL_REGISTRY_LIST", dir.join("none")),
            Some("<none>" | "<npm-unset>") => command.env_remove("KAPEL_REGISTRY_LIST"),
            Some(_) => command.env("KAPEL_REGISTRY_LIST", &registry),
            None => command.env_remove("KAPEL_REGISTRY_LIST"),
        };
        match days {
            Some(d) => command.env("KAPEL_SETTING_NEW_DEPENDENCY_MIN_AGE_DAYS", d),
            None => command.env_remove("KAPEL_SETTING_NEW_DEPENDENCY_MIN_AGE_DAYS"),
        };
        let out = command.output().map_err(|x| x.to_string())?;
        let report = std::fs::read_to_string(dir.join("report")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned() + &report,
        ))
    }

    #[cfg(unix)]
    #[test]
    fn the_dependency_age_refuses_missing_and_too_new_packages() -> Result<(), String> {
        let (code, out) = age("default", Some("x"), None)?;
        assert_eq!(code, 1);
        assert!(!out.contains("old 1.0.0") && !out.contains("mine"), "{out}");
        assert!(
            out.contains("finding: ./Cargo.lock:7 | fresh 2.0.0 is newer than 7 days"),
            "{out}"
        );
        assert!(
            out.contains("finding: ./Cargo.lock:12 | gone 3.0.0 is not in the registry list"),
            "{out}"
        );
        let (code, out) = age("short", Some("x"), Some("2"))?;
        assert_eq!(code, 1);
        assert!(!out.contains("fresh") && out.contains("gone"), "{out}");
        let (code, out) = age("long", Some("x"), Some("100"))?;
        assert_eq!(code, 1);
        assert!(out.contains("old 1.0.0 is newer than 100 days"), "{out}");
        let (code, out) = age("fraction", Some("x"), Some("1.5"))?;
        assert_eq!(code, 1);
        assert!(out.contains("finding: - | the age limit 1.5 is not"), "{out}");
        let (code, out) = age("nolist", None, None)?;
        let note = "note: dependency age not checked: no registry list prepared";
        assert_eq!((code, out), (69, format!("{note}\nmissing-tool: registry-list\n")));
        let no_deps = age("no-deps", Some("<none>"), None)?;
        assert_eq!(no_deps, (0, "note: 0 packages checked\n".to_string()));
        let (code, out) = age("kept", Some("<kept>"), Some("2"))?;
        assert_eq!(code, 69);
        assert!(
            out.contains("note: gone 3.0.0 is not in the older kept") && out.contains("missing-tool: registry-list\n"),
            "{out}"
        );
        let (code, out) = age("kept-finding", Some("<kept>"), None)?;
        assert_eq!(code, 1);
        assert!(
            out.contains("fresh 2.0.0 is newer")
                && !out.contains("finding: ./Cargo.lock:12")
                && !out.contains("missing-tool"),
            "{out}"
        );
        let (code, out) = age("unreadable", Some("<missing>"), None)?;
        assert_eq!((code, out.trim()), (1, "finding: - | registry list unreadable"));
        let (code, out) = age("uv", Some("<uv>"), None)?;
        let want = "finding: ./uv.lock:7 | flask 2.0.1 is not in the registry list\n";
        assert_eq!((code, out.as_str()), (1, want));
        let (code, out) = age("npm", Some("<npm>"), None)?;
        let want = "finding: ./package-lock.json:6 | fresh 2.0.0 is newer than 7 days\n";
        assert_eq!((code, out.as_str()), (1, want));
        assert_eq!(age("npm-unset", Some("<npm-unset>"), None)?.0, 69);
        let blind = (69, format!("{OLD_NOTE}missing-tool: nothing-to-analyse-dependencies\n"));
        assert_eq!(age("old-lock", Some("<old-lock-only>"), None)?, blind);
        let (code, out) = age("old-lock-finding", Some("<old-lock>"), None)?;
        assert_eq!(code, 1);
        assert!(out.contains(OLD_NOTE) && !out.contains("missing-tool"), "{out}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_git_does_not_track_is_judged_and_says_it_was_prepared_by_the_gate() -> Result<(), String> {
        let lock = "[[package]]\nname = \"tiny\"\nversion = \"0.2.0\"\nsource = \"registry+x\"\n";
        let list = Some("tiny|0.2.0|high|TEST-1\n");
        let (code, out) = audit("git-new", "Cargo.lock", lock, list, "high")?;
        let finding = "finding: ./Cargo.lock:2 | tiny 0.2.0 is in advisory TEST-1\n";
        assert_eq!((code, out), (1, format!("{UNLOCKED}{finding}")));
        let (code, out) = audit("git-kept", "Cargo.lock", lock, list, "high")?;
        assert_eq!((code, out.as_str()), (1, finding));
        let (code, out) = audit("git-clean", "Cargo.lock", lock, Some(""), "high")?;
        assert_eq!((code, out), (0, format!("{UNLOCKED}note: 1 packages checked\n")));
        let (code, out) = age("git-new", Some("x"), None)?;
        assert_eq!(code, 1);
        assert!(
            out.starts_with(UNLOCKED) && out.contains("fresh 2.0.0 is newer"),
            "{out}"
        );
        let (code, out) = age("git-kept", Some("x"), None)?;
        assert_eq!(code, 1);
        assert!(
            !out.contains("unlocked") && out.contains("fresh 2.0.0 is newer"),
            "{out}"
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_dependency_check_with_nothing_to_read_gives_no_result_and_says_why() -> Result<(), String> {
        let note = "note: nothing to analyse: no Cargo.lock, uv.lock, package-lock.json or requirements*.txt";
        let nothing = (69, format!("{note}\nmissing-tool: nothing-to-analyse-dependencies\n"));
        assert_eq!(audit("empty", "notes.txt", "x\n", None, "high")?, nothing);
        assert_eq!(audit("empty-list", "notes.txt", "x\n", Some(""), "high")?, nothing);
        assert_eq!(age("bare", Some("<bare>"), None)?, nothing);
        for (name, file, text) in [
            ("cargo", "Cargo.toml", "[dependencies]\nown = { path = \"../own\" }\n"),
            ("py", "pyproject.toml", "[project]\ndependencies = []\n"),
            ("npm-bare", "package.json", "{\"name\": \"x\", \"dependencies\": {}}\n"),
        ] {
            let (code, out) = audit(name, file, text, None, "high")?;
            assert!(
                code == 0 && out.starts_with("note: 0 packages checked"),
                "{name}: {out}"
            );
        }
        for (name, file, text, names) in [
            ("cargo-dep", "Cargo.toml", "[dependencies]\nserde = \"1\"\n", "serde"),
            (
                "cargo-table",
                "Cargo.toml",
                "[dependencies.serde]\nversion = \"1\"\n",
                "serde",
            ),
            (
                "py-dep",
                "pyproject.toml",
                "[project]\ndependencies = [\n  \"uvicorn[standard]>=1\",\n  \"flask\",\n]\n",
                "flask uvicorn",
            ),
            (
                "py-group",
                "pyproject.toml",
                "[dependency-groups]\ndev = [\"pytest>=8\"]\n",
                "pytest",
            ),
            (
                "npm-dep",
                "package.json",
                "{\"devDependencies\": {\"a\": \"^1\", \"own\": \"file:../own\"}}\n",
                "a",
            ),
        ] {
            let want = format!("note: 0 packages checked: no lock file prepared, unchecked: {names}\n{MISSING}");
            assert_eq!(audit(name, file, text, None, "high")?, (69, want), "{name}");
        }
        let want = format!("note: 0 packages checked: no lock file prepared, unchecked: pytest\n{MISSING}");
        assert_eq!(age("manifest", Some("<manifest>"), None)?, (69, want));
        let only = "note: dependencies declared only in setup.py\nmissing-tool: nothing-to-analyse-dependencies\n";
        let only = (69, only.to_string());
        assert_eq!(audit("setup-py", "setup.py", "x\n", None, "high")?, only);
        assert_eq!(age("setup-py", Some("<setup>"), None)?, only);
        let want = format!("note: 0 packages checked: no lock file prepared, unchecked: flask uvicorn\n{MISSING}");
        assert_eq!(age("setup-cfg", Some("<setup-cfg>"), None)?, (69, want));
        let inline = "[options]\ninstall_requires = requests==2\n";
        let want = format!("note: 0 packages checked: no lock file prepared, unchecked: requests\n{MISSING}");
        assert_eq!(audit("cfg", "setup.cfg", inline, None, "high")?, (69, want));
        for (name, file, text) in [
            (
                "beside-build",
                "pyproject.toml",
                "[build-system]\nrequires = [\"setuptools\"]\n",
            ),
            ("beside-tool", "setup.cfg", "[flake8]\nmax-line-length = 100\n"),
            ("beside-editable", "requirements.txt", "# x\n-e .\n"),
        ] {
            assert_eq!(audit(name, file, text, None, "high")?, only, "{name}");
            assert_eq!(audit(name, file, text, Some(""), "high")?, only, "{name}");
        }
        for (name, file, text) in [
            ("beside-empty", "pyproject.toml", "[project]\ndependencies = []\n"),
            ("beside-cfg-empty", "setup.cfg", "[options]\ninstall_requires =\n"),
            ("beside-range", "requirements.txt", "flask>=2\n"),
        ] {
            let (code, out) = audit(name, file, text, None, "high")?;
            assert!(
                code == 0 && out.starts_with("note: 0 packages checked"),
                "{name}: {out}"
            );
        }
        let (code, out) = audit("counted", "requirements.txt", "flask==2.0.1\n", Some(""), "high")?;
        assert_eq!((code, out.as_str()), (0, "note: 1 packages checked\n"));
        Ok(())
    }

    #[cfg(unix)]
    fn analyse(
        name: &str,
        file: &str,
        program: &str,
        args: &str,
        line: &str,
        exit: i32,
    ) -> Result<(i32, String), String> {
        use std::process::Command;
        let dir = std::env::temp_dir().join(format!("kapel-static-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).map_err(|x| x.to_string())?;
        let script = dir.join("check.sh");
        std::fs::write(&script, CHECKS[6].3).map_err(|x| x.to_string())?;
        for name in file.split(',') {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().ok_or("no parent")?).map_err(|x| x.to_string())?;
            std::fs::write(path, "").map_err(|x| x.to_string())?;
        }
        if !program.is_empty() {
            let tool = dir.join(program);
            std::fs::create_dir_all(tool.parent().ok_or("no parent")?).map_err(|x| x.to_string())?;
            // With "log" the tool reports its arguments and fails only a run that holds `line`.
            let body = if args == "log" {
                format!("echo \"run: $*\" >>\"$KAPEL_TOOL_REPORT\"\ncase \"$*\" in *'{line}'*) exit {exit};; esac\n")
            } else {
                format!("[ -z '{args}' ] || [ \"$*\" = '{args}' ] || exit 2\necho '{line}'\nexit {exit}\n")
            };
            crate::testdir::write_exec(&tool, &format!("#!/bin/sh\n{body}")).map_err(|x| x.to_string())?;
        }
        std::os::unix::fs::symlink("/usr/bin/sed", dir.join("bin/sed")).map_err(|x| x.to_string())?;
        let out = Command::new("/bin/bash")
            .arg(&script)
            .current_dir(&dir)
            .env("PATH", dir.join("bin"))
            .env("KAPEL_TOOL_REPORT", dir.join("report"))
            .env("KAPEL_ESLINT", dir.join("prepared/eslint"))
            .env("KAPEL_ESLINT_CONFIG", "default.mjs")
            .output()
            .map_err(|x| x.to_string())?;
        let report = std::fs::read_to_string(dir.join("report")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        Ok((
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned() + &report,
        ))
    }

    #[cfg(unix)]
    #[test]
    fn the_static_analysis_runs_the_analyser_of_each_stack() -> Result<(), String> {
        let cargo = "bin/cargo";
        let wrong = "src/lib.rs:7:5: error: this is wrong";
        let (code, out) = analyse("red", "Cargo.toml", cargo, "", wrong, 101)?;
        assert_eq!(code, 1);
        assert!(out.contains("finding: src/lib.rs:7 | error: this is wrong"), "{out}");
        assert_eq!(analyse("green", "Cargo.toml", cargo, "", wrong, 0)?.0, 0);
        let (code, out) = analyse(
            "no-clippy",
            "Cargo.toml",
            cargo,
            "",
            "error: no such command: `clippy`",
            101,
        )?;
        assert_eq!(code, 69);
        assert!(
            out.contains("missing-tool: cargo-clippy\n") && !out.contains("finding"),
            "{out}"
        );
        let (code, out) = analyse(
            "not-installed",
            "Cargo.toml",
            cargo,
            "",
            "error: cargo-clippy is not installed for the toolchain stable",
            1,
        )?;
        assert_eq!(code, 69);
        assert!(
            out.contains("missing-tool: cargo-clippy\n") && !out.contains("finding"),
            "{out}"
        );
        let (code, out) = analyse("mixed", "Cargo.toml,pyproject.toml", cargo, "", wrong, 101)?;
        assert_eq!(code, 1);
        assert!(
            out.contains("finding: src/lib.rs:7 | error: this is wrong") && out.contains("missing-tool: bandit\n"),
            "{out}"
        );
        let unlocked =
            "clippy --offline --all-targets --message-format short -- -D clippy::correctness -D clippy::suspicious";
        assert_eq!(analyse("unlocked", "Cargo.toml", cargo, unlocked, "", 0)?.0, 0);
        let locked = unlocked.replacen("clippy", "clippy --locked", 1);
        assert_eq!(analyse("locked", "Cargo.toml,Cargo.lock", cargo, &locked, "", 0)?.0, 0);
        let (code, out) = analyse("no-cargo", "Cargo.toml", "", "", "", 0)?;
        assert_eq!((code, out.contains("missing-tool: cargo-clippy")), (69, true));
        let none = analyse("none", "notes.txt", cargo, "", wrong, 101)?;
        let want = "note: nothing to analyse: no Cargo.toml, pyproject.toml, setup.py, setup.cfg, requirements*.txt or package.json\n";
        assert_eq!(none, (69, format!("{want}missing-tool: nothing-to-analyse-static\n")));
        let (code, out) = analyse("python", "pyproject.toml", "", "", "", 0)?;
        assert_eq!(code, 69);
        assert!(
            out.contains("note: bandit is not installed") && out.contains("missing-tool: bandit\n"),
            "{out}"
        );
        let template = "-q -r . -f custom --msg-template finding: {relpath}:{line} | {test_id} {msg}";
        let bandit = analyse(
            "bandit",
            "requirements.txt",
            "bin/bandit",
            template,
            "finding: a.py:3 | B101 assert used",
            1,
        )?;
        assert_eq!(bandit, (1, "finding: a.py:3 | B101 assert used\n".to_string()));
        assert_eq!(
            analyse("bandit-green", "requirements.txt", "bin/bandit", template, "", 0)?.0,
            0
        );
        for (name, file) in [("setup-py", "setup.py"), ("requirements-dev", "requirements-dev.txt")] {
            let (code, out) = analyse(name, file, "bin/bandit", "log", "-r .", 1)?;
            assert!(code == 1 && out.starts_with("run: -q -r . "), "{name}: {out}");
        }
        let (code, out) = analyse("ts-missing", "package.json", "", "", "", 0)?;
        assert_eq!(code, 69);
        assert!(
            out.contains("missing-tool: eslint\n") && !out.contains("finding"),
            "{out}"
        );
        let eslint = "node_modules/.bin/eslint";
        let own = ". --no-color -f stylish";
        let dir = std::env::temp_dir().join(format!("kapel-static-{}-ts", std::process::id()));
        let rows = format!(
            "\n{}/src/a.ts\n  4:2  error  Unexpected any  no-explicit-any\n  9:1  warning  Parsing error: x\n\n2 problems",
            dir.display()
        );
        let (code, out) = analyse("ts", "package.json", eslint, own, &rows, 1)?;
        let found = "finding: src/a.ts:4 | [no-explicit-any] Unexpected any\nfinding: src/a.ts:9 | Parsing error: x";
        assert_eq!((code, out.trim()), (1, found));
        assert_eq!(analyse("ts-green", "package.json", eslint, own, "", 0)?.0, 0);
        let broken = "Oops\n\nConfig failed:\n  no such plugin\n    at load";
        let (code, out) = analyse("ts-broken", "package.json", eslint, own, broken, 2)?;
        let why = "finding: eslint | exit code 2: Config failed:   no such plugin     at load\n";
        assert_eq!((code, out.as_str()), (1, why));
        let prepared = "prepared/eslint";
        let default = ". --config default.mjs --no-color -f stylish";
        assert_eq!(analyse("ts-default", "package.json", prepared, default, "", 0)?.0, 0);
        for (name, files) in [
            ("ts-flat", "package.json,eslint.config.js"),
            ("ts-rc", "package.json,.eslintrc.json"),
        ] {
            assert_eq!(analyse(name, files, prepared, own, "", 0)?.0, 0, "{name}");
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn bandit_skips_only_the_assert_rule_and_only_in_test_files() -> Result<(), String> {
        let files = "pyproject.toml,app.py,test_util/code.py,test_a.py,pkg/b_test.py,conftest.py,tests/helper.py";
        let report = "-f custom --msg-template finding: {relpath}:{line} | {test_id} {msg}";
        let default = ".svn,CVS,.bzr,.hg,.git,__pycache__,.tox,.eggs,*.egg";
        let code_run = format!("run: -q -r . -x {default},./test_a.py,*/tests/*,*/conftest.py,*_test.py {report}\n");
        let test_run =
            format!("run: -q --skip B101 {report} ./conftest.py ./pkg/b_test.py ./test_a.py ./tests/helper.py\n");
        // Either run alone makes the check red, and both always run.
        for (name, red, code) in [
            ("split-code", "-r .", 1),
            ("split-tests", "--skip", 1),
            ("split-green", "none", 0),
        ] {
            let got = analyse(name, files, "bin/bandit", "log", red, 1)?;
            assert_eq!(got, (code, format!("{code_run}{test_run}")), "{name}");
        }
        let got = analyse("split-none", "pyproject.toml,app.py", "bin/bandit", "log", "none", 1)?;
        assert_eq!(got, (0, format!("run: -q -r . {report}\n")));
        Ok(())
    }

    #[test]
    fn the_release_settings_parse_and_carry_their_defaults() -> Result<(), String> {
        let expected = [
            ("licence_check", "report", "spdx"),
            ("version_rule", "semver", "semver"),
            ("changelog", "on", "keep-a-changelog"),
            ("commit_trailers", "on", "conventional-commits"),
            ("release_files", "stable", "slsa-sbom"),
            ("locked_build", "on", "reproducible-build"),
        ];
        for (name, default, norm) in expected {
            let d = declared(name)?;
            assert_eq!(d.group, "release");
            assert_eq!(d.default, Value::Text(default.into()));
            assert_eq!(d.norm.as_deref(), Some(norm));
            assert!(!d.reason.is_empty());
        }
        Ok(())
    }

    #[test]
    fn the_observability_setting_is_off_by_default_and_held_by_its_norm() -> Result<(), String> {
        let d = declared("telemetry_skeleton")?;
        assert_eq!(d.group, "observability");
        assert_eq!(d.default, Value::Text("off".into()));
        assert_eq!(d.norm.as_deref(), Some("opentelemetry"));
        assert!(!d.reason.is_empty());
        let package = crate::wire_register::default_package()?;
        let text = |id: &str| package.elements.iter().find(|e| e.id == id).map(|e| e.text.clone());
        let norm = kapel_env::norms::parse_norm(&text("norm-opentelemetry").ok_or("norm missing")?)
            .map_err(|x| format!("{x:?}"))?;
        assert_eq!(norm.version, "semantic conventions");
        assert_eq!(norm.clauses[0].elements, ["api-logging", "err-context"]);
        Ok(())
    }

    #[test]
    fn the_levels_default_to_none_and_rise_for_a_networked_project() -> Result<(), String> {
        let text = |v: &str| Value::Text(v.into());
        let expected = [
            ("asvs_level", "none", "1", "owasp-asvs"),
            ("personal_data", "none", "on", "personal-data"),
        ];
        for (name, plain, networked, norm) in expected {
            let d = declared(name)?;
            assert_eq!(d.group, "security");
            assert_eq!(d.norm.as_deref(), Some(norm));
            assert_eq!(d.default_for(&[]).0, &text(plain));
            assert_eq!(d.default_for(&[Fact::Networked]).0, &text(networked));
        }
        let llm = declared("llm_app")?;
        assert_eq!(llm.default_for(&[Fact::Networked]).0, &text("off"));
        assert_eq!(llm.norm.as_deref(), Some("owasp-llm"));
        Ok(())
    }

    #[test]
    fn the_package_validates_and_holds_the_norms() -> Result<(), String> {
        let package = crate::wire_register::default_package()?;
        assert_eq!(package.validate(), Ok(()));
        assert!(package.elements.iter().any(|e| e.id == "secret-search-gate"));
        for name in [
            "iso-iec-25010",
            "iso-iec-29148",
            "kapel-gate-integrity",
            "petrovic-mutants",
            "se-at-google",
            "iso-iec-29119-4",
            "wcag",
            "nist-sp-800-218",
            "owasp-asvs",
            "personal-data",
            "owasp-llm",
            "prompt-injection",
            "spdx",
            "semver",
            "keep-a-changelog",
            "conventional-commits",
            "slsa-sbom",
            "reproducible-build",
            "opentelemetry",
            "dora",
        ] {
            let id = format!("norm-{name}");
            let found = package.elements.iter().find(|e| e.id == id);
            let element = found.ok_or_else(|| format!("{id} is missing"))?;
            assert_eq!((element.kind, element.class), (ElementKind::Norm, Class::Quality));
            let norm = kapel_env::norms::parse_norm(&element.text).map_err(|x| format!("{id}: {x:?}"))?;
            assert_eq!(norm.name, name);
            let held = match name {
                "petrovic-mutants" => Some("sec-sensitive"),
                "wcag" => Some("ui-access"),
                "nist-sp-800-218" => Some("sec-secrets"),
                "prompt-injection" => Some("data-not-instructions"),
                _ => None,
            };
            if let Some(rule) = held {
                assert!(norm.clauses.iter().any(|c| c.elements.iter().any(|e| e == rule)));
                let holder = package.elements.iter().find(|e| e.id == rule);
                assert_eq!(holder.map(|e| e.kind), Some(ElementKind::Rule));
            }
        }
        Ok(())
    }

    #[test]
    fn the_norm_clauses_name_existing_checks_and_the_security_group_counts_them() -> Result<(), String> {
        let package = crate::wire_register::default_package()?;
        let mut values = std::collections::BTreeMap::new();
        for e in package.elements.iter().filter(|e| e.kind == ElementKind::Setting) {
            let d = parse_declaration(&e.text).map_err(|x| format!("{}: {x:?}", e.id))?;
            values.insert(d.name, d.default);
        }
        let marks = kapel_env::normmark::mark_norms(&package, &values);
        for (norm, _) in &marks.norms {
            for id in norm.clauses.iter().flat_map(|c| &c.elements) {
                assert!(package.elements.iter().any(|e| &e.id == id), "{}: {id}", norm.name);
            }
        }
        let security = marks.groups.get(&Some("security".to_string()));
        assert_eq!(security.map(|c| c.held_by_checks), Some(4));
        for name in ["reproducible-build", "wcag"] {
            let found = marks.norms.iter().find(|(n, _)| n.name == name);
            let (_, clauses) = found.ok_or(format!("{name} is missing"))?;
            let checked = clauses.iter().any(|mark| {
                matches!(mark, kapel_env::normmark::Mark::Held(h) if h.iter().any(|e| e.kind == ElementKind::Check))
            });
            assert!(checked, "{name}");
        }
        Ok(())
    }

    #[test]
    fn the_dora_norm_has_five_clauses_each_naming_a_metric_or_a_difference() -> Result<(), String> {
        let package = crate::wire_register::default_package()?;
        let found = package.elements.iter().find(|e| e.id == "norm-dora");
        let element = found.ok_or("norm-dora is missing")?;
        let norm = kapel_env::norms::parse_norm(&element.text).map_err(|x| format!("{x:?}"))?;
        assert_eq!(norm.version, "five metrics");
        assert_eq!(norm.clauses.len(), 5);
        for clause in &norm.clauses {
            let t = &clause.title;
            assert!(t.contains("Kapel") || t.contains("differs"), "{t}");
            assert!(clause.elements.is_empty());
        }
        Ok(())
    }

    #[test]
    fn the_decision_record_and_performance_templates_are_held_by_their_norms() -> Result<(), String> {
        let package = crate::wire_register::default_package()?;
        assert_eq!(package.validate(), Ok(()));
        let find = |id: &str| {
            package
                .elements
                .iter()
                .find(|e| e.id == id)
                .ok_or(format!("{id} is missing"))
        };
        for (norm, version, holder) in [
            ("decision-records", "rule design-decision", "decision-record-template"),
            ("iso-iec-25010-performance", "2023", "performance-requirement-sample"),
        ] {
            let parsed =
                kapel_env::norms::parse_norm(&find(&format!("norm-{norm}"))?.text).map_err(|x| format!("{x:?}"))?;
            assert_eq!(parsed.version, version);
            assert!(parsed.clauses.iter().any(|c| c.elements.iter().any(|e| e == holder)));
            let rule = find(holder)?;
            assert_eq!((rule.kind, rule.class), (ElementKind::Rule, Class::Quality));
        }
        Ok(())
    }

    #[test]
    fn the_signs_parse_and_a_python_skip_mark_is_found() -> Result<(), String> {
        let package = crate::wire_register::default_package()?;
        assert_eq!(package.validate(), Ok(()));
        let mut parsed = Vec::new();
        for (name, _) in SIGNS {
            let id = format!("signs-{name}");
            let found = package.elements.iter().find(|e| e.id == id);
            let element = found.ok_or_else(|| format!("{id} is missing"))?;
            assert_eq!(
                (element.kind, element.class, element.enabled),
                (ElementKind::Signs, Class::Quality, true)
            );
            parsed.push(kapel_code::signsdata::parse_signs(&element.text).map_err(|x| x.to_string())?);
        }
        assert!(!parsed[0].types_checked() && parsed[1].types_checked() && parsed[2].types_checked());
        let file = |text: &str| {
            [kapel_code::codemap::SourceFile {
                path: "t.py".into(),
                text: text.into(),
            }]
        };
        let old = file("def test_a():\n    assert 1\n");
        let new = file("@pytest.mark.skip\ndef test_a():\n    assert 1\n");
        let found = kapel_code::testchange::weakened_tests(&old, &new, &parsed);
        assert_eq!(found, [kapel_gate::weaken::Weakening::Skipped("t.py::a".into())]);
        Ok(())
    }

    #[test]
    fn the_security_questions_are_quality_rules_with_their_texts() -> Result<(), String> {
        let all = elements();
        for (id, start) in [
            (
                "question-security-rule",
                "Does the change break one of the security rules",
            ),
            ("question-security-behaviour", "Does the change hold behaviour"),
        ] {
            let rule = all.iter().find(|e| e.id == id).ok_or("question is missing")?;
            assert_eq!((rule.kind, rule.class), (ElementKind::Rule, Class::Quality));
            assert!(rule.text.starts_with(start));
        }
        Ok(())
    }

    #[test]
    fn the_tests_question_is_a_quality_rule_with_its_text() -> Result<(), String> {
        let all = elements();
        let rule = all
            .iter()
            .find(|e| e.id == "question-tests")
            .ok_or("question-tests is missing")?;
        assert_eq!((rule.kind, rule.class), (ElementKind::Rule, Class::Quality));
        assert!(
            rule.text
                .starts_with("Do the tests cover the boundary values and the invalid inputs")
        );
        Ok(())
    }

    #[test]
    fn the_accessibility_check_reads_as_a_gate_check_and_only_a_user_interface_runs_it() -> Result<(), String> {
        use kapel_env::change::Actor;
        use kapel_env::package::{Package, Version};
        use kapel_journal::Who;
        use kapel_model::Role;
        use kapel_system::{record::Author, system::System};
        use kapel_wire::systemchecks::system_checks_when;
        use kapel_wire::systemword::{Asked, create_system};
        let package = crate::wire_register::default_package()?;
        assert_eq!(package.validate(), Ok(()));
        let both: Vec<_> = elements()
            .into_iter()
            .filter(|e| e.id.ends_with("ui_accessibility"))
            .collect();
        let e = both
            .iter()
            .find(|e| e.kind == ElementKind::Check)
            .cloned()
            .ok_or("the check is missing")?;
        assert_eq!((e.kind, e.class, e.enabled), (ElementKind::Check, Class::Quality, true));
        let scope = read_scope(&e.text).map_err(|x| x.to_string())?;
        assert_eq!(scope.step, Step::Gate);
        assert_eq!(scope.setting.as_deref(), Some("ui_accessibility"));
        assert_eq!(scope.setting_value.as_deref(), Some("check"));
        assert_eq!(scope.when_key.as_deref(), Some("user_interface"));

        let dir = std::env::temp_dir().join(format!("kapel-ui-access-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let mut core = kapel_core::core::Core::open(&dir.join("j.jsonl")).map_err(|x| x.to_string())?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let author = Author::new(who).map_err(|x| format!("{x:?}"))?;
        let asked = Asked {
            project: "p",
            actor: &Actor::Center,
            author: &author,
        };
        let web = System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![],
            rules: vec![],
            utilities: vec![],
            hooks: vec![],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(1),
                elements: both,
                docs: vec![],
            },
        };
        create_system(&mut core, asked, web).map_err(|x| format!("{x:?}"))?;
        let given = serde_json::json!({"seq": 0, "kind": "unit_given_out", "project": "p", "unit": "U-1",
            "who": {"role": "program"}, "data": {"system": "web"}});
        core.record(serde_json::from_value(given).map_err(|x| x.to_string())?)
            .map_err(|x| x.to_string())?;
        for (has, want) in [(false, 0), (true, 1)] {
            let got = system_checks_when("p", "U-1", core.events_after(0), &|key| has && key == "user_interface");
            assert_eq!(got.map_err(|x| x.to_string())?.len(), want);
        }
        std::fs::remove_dir_all(&dir).map_err(|x| x.to_string())
    }

    #[cfg(unix)]
    #[test]
    fn the_skeleton_accessibility_check_asks_only_a_user_interface_for_a_command() -> Result<(), String> {
        use std::process::Command;
        let check = elements()
            .into_iter()
            .find(|e| e.id == "check-ui_accessibility_declared")
            .ok_or("the check is missing")?;
        let scope = read_scope(&check.text).map_err(|x| x.to_string())?;
        assert_eq!(scope.step, Step::Skeleton);
        assert_eq!(scope.setting.as_deref(), Some("ui_accessibility"));
        assert_eq!(scope.setting_value.as_deref(), Some("check"));
        let dir = std::env::temp_dir().join(format!("kapel-ui-declared-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".kapel")).map_err(|x| x.to_string())?;
        for (toml, want) in [
            ("", 0),
            ("user_interface = false\n", 0),
            ("user_interface = true\n", 1),
            ("user_interface = true\naccessibility_command = \"\"\n", 1),
            ("user_interface = true\naccessibility_command = \"run-checks\"\n", 0),
        ] {
            std::fs::write(dir.join(".kapel/project.toml"), toml).map_err(|x| x.to_string())?;
            let status = Command::new("bash")
                .args(["-c", &check.text])
                .current_dir(&dir)
                .status()
                .map_err(|x| x.to_string())?;
            assert_eq!(status.code(), Some(want), "{toml}");
        }
        std::fs::remove_dir_all(&dir).map_err(|x| x.to_string())
    }

    #[cfg(unix)]
    #[test]
    fn the_accessibility_command_keeps_the_failure_of_a_pipeline() -> Result<(), String> {
        use std::process::Command;
        let check = elements()
            .into_iter()
            .find(|e| e.kind == ElementKind::Check && e.id.ends_with("ui_accessibility"))
            .ok_or("the check is missing")?;
        let dir = std::env::temp_dir().join(format!("kapel-ui-pipe-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".kapel")).map_err(|x| x.to_string())?;
        std::fs::write(dir.join("check.sh"), &check.text).map_err(|x| x.to_string())?;
        for (command, want) in [("false | true", 1), ("true | true", 0)] {
            let toml = format!("accessibility_command = \"{command}\"\n");
            std::fs::write(dir.join(".kapel/project.toml"), toml).map_err(|x| x.to_string())?;
            let status = Command::new("bash")
                .arg("check.sh")
                .current_dir(&dir)
                .status()
                .map_err(|x| x.to_string())?;
            assert_eq!(status.code(), Some(want), "{command}");
        }
        std::fs::remove_dir_all(&dir).map_err(|x| x.to_string())
    }

    #[cfg(unix)]
    #[test]
    fn both_accessibility_checks_read_the_command_the_same_way() -> Result<(), String> {
        use std::process::Command;
        let all = elements();
        let text = |id: &str| all.iter().find(|e| e.id == id).map(|e| e.text.clone());
        let gate = text("check-ui_accessibility").ok_or("the gate check is missing")?;
        let skeleton = text("check-ui_accessibility_declared").ok_or("the skeleton check is missing")?;
        let dir = std::env::temp_dir().join(format!("kapel-ui-quoting-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".kapel")).map_err(|x| x.to_string())?;
        let run = |script: &str, line: &str| -> Result<(Option<i32>, String), String> {
            let toml = format!("user_interface = true\n{line}\n");
            std::fs::write(dir.join(".kapel/project.toml"), toml).map_err(|x| x.to_string())?;
            let out = Command::new("bash")
                .args(["-c", script])
                .current_dir(&dir)
                .output()
                .map_err(|x| x.to_string())?;
            Ok((out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned()))
        };
        for (value, code) in [
            (r#"'sh -c "exit 7"'"#, 7),
            (r#""sh -c \"exit 5\"""#, 5),
            (r#""exit 3" # the check"#, 3),
            (r#"'exit 4'# the 'quoted' check"#, 4),
            (r#"'test "a # b" = "a # b"'"#, 0),
            (r#""test $(printf %s 'a\\b' | wc -c) -eq 3""#, 0),
            (r#"'test $(printf %s "a\b" | wc -c) -eq 3'"#, 0),
        ] {
            let line = format!("accessibility_command = {value}");
            assert_eq!(run(&skeleton, &line)?, (Some(0), String::new()), "{value}");
            assert_eq!(run(&gate, &line)?.0, Some(code), "{value}");
        }
        let unreadable = [
            "",
            r#""""#,
            "''",
            r#""   ""#,
            "'  '",
            r#""""true""""#,
            "'''true'''",
            "true",
            r#""true"#,
            "'true",
            r#""true" extra"#,
            "'true' 'more'",
            r#""printf a\tb""#,
        ];
        let lines = unreadable.map(|value| format!("accessibility_command = {value}"));
        for line in lines.iter().map(String::as_str).chain([""]) {
            let (code, finding) = run(&skeleton, line)?;
            assert_eq!(code, Some(1), "{line}");
            assert!(finding.starts_with("finding: .kapel/project.toml | "), "{finding}");
            let forms = r#"as "command" (escapes \" and \\ only) or 'command'"#;
            assert!(finding.contains(forms), "{finding}");
            assert_eq!(run(&gate, line)?, (code, finding), "{line}");
        }
        std::fs::remove_dir_all(&dir).map_err(|x| x.to_string())
    }
}
