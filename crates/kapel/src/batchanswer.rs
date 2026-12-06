//! A batch reviewer's answer split into one answer for each of its units (R-057).

use kapel_gate::batch::parse_batch_verdicts;
use kapel_journal::Recorded;

/// Each unit of the reviewer `number` with its answer, as a reviewer of that unit alone would give it;
/// a unit of a batch whose verdict is not read has none. Without a `text` no unit has one.
pub(crate) fn answers(
    events: &[Recorded],
    project: &str,
    number: &str,
    unit: &str,
    text: Option<&str>,
) -> Vec<(String, Option<String>)> {
    // The units of the batch review of this session; none for any other session.
    let units: Vec<String> = (events.iter().map(Recorded::event))
        .filter(|e| e.kind == "batch_review_started" && e.project == project)
        .filter(|e| e.data.as_ref().is_some_and(|data| data["session"] == number))
        .filter_map(|e| e.unit.clone())
        .collect();
    if units.is_empty() {
        return vec![(unit.to_owned(), text.map(str::to_owned))];
    }
    let own = |(passed, reasons): (bool, String)| {
        let word = if passed { "pass" } else { "fail" };
        format!("VERDICT: {word}\n{reasons}")
    };
    let read = parse_batch_verdicts(text.unwrap_or_default(), &units).into_iter();
    read.map(|(unit, verdict)| (unit, verdict.map(own))).collect()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use crate::serve::{ServeOptions, build_driver};
    use crate::testdir::TestDir;
    use kapel_core::core::Core;
    use serde_json::{Value, json};
    use std::process::Command;
    use std::time::{Duration, Instant};

    const PROJECT: &str = r#"
name = "sample"
plan = "plan.toml"
requirements = "reqs.md"
main_branch = "main"
units_folder = "../units"
required_systems = ["linux"]
env_version = "1"
roles.executor = { model = "m1", effort = "low" }
roles.reviewer = { model = "m1", effort = "low" }
"#;

    const PLAN: &str = r#"
wave = 1
item = [{ id = "P-1", title = "t", parent = ["R-001"], wave = 1 }]
unit = [
  { id = "U-1", item = "P-1", title = "t", files = ["tests/U-1"], size = 5, check = "true", what = "w" },
  { id = "U-2", item = "P-1", title = "t", files = ["tests/U-2"], size = 5, check = "true", what = "w" },
  { id = "U-3", item = "P-1", title = "t", files = ["tests/U-3"], size = 5, check = "true", what = "w" },
]
"#;

    /// An executor commits one test file. The batch reviewer notes its folder and gives the answer of the
    /// file `<program>.answer`; without that file it ends before its result.
    const CLAUDE: &str = r#"#!/bin/sh
while read -r line; do
    case "$line" in *'"type":"user"'*) ;; *) continue ;; esac
    case "$line" in
        *'## UNIT'*) pwd -P > "$0.pwd"; [ -f "$0.answer" ] || exit 0; answer=$(cat "$0.answer") ;;
        *)
            # The hand-in waits until all three lines run, so that one reviewer takes the three.
            while [ "$(ls -d ../U-? | wc -l)" -lt 3 ]; do sleep 0.05; done
            mkdir -p tests && echo x > "tests/$(basename "$PWD")" && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm work || exit 1
            answer=done ;;
    esac
    printf '%s\n' '{"type":"system","subtype":"init","session_id":"s","model":"m1","capabilities":[]}'
    printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"session_id":"s","result":"'"$answer"'"}'
done
"#;

    #[test]
    fn a_batch_reviewer_gives_each_unit_its_own_verdict_and_a_dropped_one_none()
    -> Result<(), Box<dyn std::error::Error>> {
        let answer = r"UNIT U-1\nVERDICT: pass\nsmall\nFINDING: a.rs | 3 | name it | test -f a.rs\nUNIT U-2\nVERDICT: fail\ncomplex\nFINDING: b.rs | 4 | split it | -\nUNIT U-3\nfine";
        for answer in [Some(answer), None] {
            let dir = TestDir::new("batchanswer", if answer.is_some() { "answered" } else { "dropped" })?;
            let repo = dir.join("repo");
            std::fs::create_dir_all(repo.join(".kapel"))?;
            std::fs::write(repo.join(".kapel/project.toml"), PROJECT)?;
            std::fs::write(repo.join("plan.toml"), PLAN)?;
            std::fs::write(repo.join("reqs.md"), "### R-001 One\n- What: a thing\n")?;
            // A child writes the script: no handle of this process can keep it busy when it is run.
            let setup = r#"printf '%s' "$1" > ../claude && chmod +x ../claude && git init -q -b main && git add -A &&
                git -c user.name=t -c user.email=t@localhost -c commit.gpgsign=false commit -qm start"#;
            let mut sh = Command::new("sh");
            assert!(
                sh.args(["-c", setup, "sh", CLAUDE])
                    .current_dir(&repo)
                    .status()?
                    .success()
            );
            if let Some(answer) = answer {
                std::fs::write(dir.join("claude.answer"), answer)?;
            }
            let mut core = Core::open(&dir.join("journal.jsonl"))?;
            let options = ServeOptions {
                project: repo.clone(),
                config_text: "usage_assumed_percent = 10".into(),
                claude: dir.join("claude").to_string_lossy().into_owned(),
            };
            let mut driver = build_driver(&mut core, options)?;
            // The first event of this kind of the unit.
            let first = |core: &Core, kind: &str, unit: &str| {
                let mut events = core.events_after(0).iter().map(|r| r.event());
                let found = events.find(|e| e.kind == kind && e.unit.as_deref() == Some(unit));
                found.map(|e| e.data.clone().unwrap_or_default())
            };
            let outcome = |core: &Core, unit: &str| {
                let verdict = first(core, "review_verdict", unit).map(|data| data["accepted"].clone());
                verdict.or_else(|| first(core, "review_failed", unit).map(|_| Value::Null))
            };
            let units = ["U-1", "U-2", "U-3"];
            let deadline = Instant::now() + Duration::from_secs(60);
            while units.iter().any(|unit| outcome(&core, unit).is_none()) && Instant::now() < deadline {
                driver.turn(&mut core);
                std::thread::sleep(Duration::from_millis(20));
            }
            let got: Vec<_> = units.iter().map(|unit| outcome(&core, unit)).collect();
            let none = [Value::Null, Value::Null, Value::Null];
            let want = answer.map_or(none, |_| [json!(true), json!(false), Value::Null]);
            assert_eq!(got, want.map(Some));
            let folder = std::fs::read_to_string(dir.join("claude.pwd"))?;
            assert_eq!(std::path::Path::new(folder.trim()), repo.canonicalize()?);
            // Each verdict file carries the commit its unit handed in and a fingerprint of its own.
            let mut fingerprints = std::collections::BTreeSet::new();
            let judged = if answer.is_some() { 2 } else { 0 };
            for unit in &units[..judged] {
                let file = repo.join(format!(".git/kapel/verdicts/{unit}.json"));
                let file: Value = serde_json::from_str(&std::fs::read_to_string(file)?)?;
                let handed = first(&core, "result_handed_in", unit).ok_or("no hand-in")?;
                assert_eq!(file["commit"], handed["commit"]);
                fingerprints.insert(file["fingerprint"].to_string());
            }
            assert_eq!(fingerprints.len(), judged);
            // Each unit's finding became an edit proposal of that unit alone; a dropped answer gave none.
            let proposed = |unit: &str| first(&core, "edit_proposed", unit).map(|data| data["what"].clone());
            let want = answer.map(|_| [Some(json!("name it")), Some(json!("split it")), None]);
            let got = units.map(|unit| proposed(unit));
            assert_eq!(got, want.unwrap_or([None, None, None]));
        }
        Ok(())
    }
}
