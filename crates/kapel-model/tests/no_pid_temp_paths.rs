//! No test names a temp path by the process id: tests take their folders from the shared testdir module.

use std::path::{Path, PathBuf};

const HELPER: &str = "kapel_model::testdir::TestDir";

const SKIPPED: [&str; 2] = ["kapel-model/src/testdir.rs", "kapel-model/tests/no_pid_temp_paths.rs"];

const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "kapel-code/src/mapfs.rs",
        ".code-map-",
        "product: a part file beside the code map",
    ),
    (
        "kapel-runs/src/envcommands.rs",
        r#"format!(".{tool}."#,
        "product: a part file beside a command",
    ),
    (
        "kapel-runs/src/listkeep.rs",
        r#"}.new""#,
        "product: a draft beside a kept list",
    ),
    (
        "kapel-runs/src/local.rs",
        "kapel-report.",
        "product: the report of one gate run",
    ),
    (
        "kapel-runs/src/local.rs",
        "kapel-lists",
        "product: the lists of one gate run",
    ),
    (
        "kapel-runs/src/local.rs",
        "prepare.log.",
        "product: the log of one prepare call",
    ),
    (
        "kapel-runs/src/pylock.rs",
        "pylock-scratch-",
        "product: a scratch folder under the store",
    ),
    (
        "kapel-runs/src/winstep.rs",
        "kapel-winstep-",
        "product: the output of one Windows step",
    ),
    (
        "kapel-winsandbox/src/desktop.rs",
        "kapel-{}-{:016x}",
        "product: a desktop name, not a path",
    ),
    (
        "kapel-wire/src/rollbackbranch.rs",
        "kapel-revert-",
        "product: the folder of one revert",
    ),
    (
        "kapel-wire/src/unitclone.rs",
        "kapel-index-",
        "product: a temporary git index",
    ),
    (
        "kapel/src/detach.rs",
        "core-{}-{nonce}.pid",
        "product: the answer file of a core start",
    ),
    (
        "kapel/src/fastjob.rs",
        "fast-{}-{}",
        "product: the folder of one fast run",
    ),
    (
        "kapel/src/fullrunner.rs",
        "bisect-{number}",
        "product: the folder of one bisect",
    ),
    (
        "kapel/src/fullrunner.rs",
        "rollback-{unit}",
        "product: the folder of one rollback",
    ),
    (
        "kapel/src/fullrunner.rs",
        "full-{number}",
        "product: the folder of one full run",
    ),
    ("kapel/src/gatejob.rs", "gate-{unit}", "product: the folder of one gate"),
    (
        "kapel/src/mergestack.rs",
        "merge-{unit}",
        "product: the folder of one merge",
    ),
    (
        "kapel/src/mutantstore.rs",
        r#".part""#,
        "product: a part file beside the mutant store",
    ),
    (
        "kapel/src/remotemanifests.rs",
        "kapel-manifests-",
        "product: copies of device manifests",
    ),
    (
        "kapel/src/remoterun.rs",
        "kapel-report-",
        "product: the report read back from a device",
    ),
    (
        "kapel/src/sessiontask.rs",
        "l.tag.record.number",
        "product: the tag of a session argument file",
    ),
    (
        "kapel/src/skeletonrun.rs",
        "gate-{unit}",
        "product: the folder of one gate",
    ),
    (
        "kapel/src/standin.rs",
        r#".append(".pids""#,
        "the stand-in program records its pid as file content",
    ),
    (
        "kapel/src/standin.rs",
        r#"assert_eq!(read(".pids")"#,
        "the test reads that recorded pid",
    ),
    (
        "kapel/src/suitetimes.rs",
        "{TIMES}",
        "product: a part file beside the suite times",
    ),
    (
        "kapel/src/systemsgate.rs",
        "gate-{unit}",
        "product: the folder of one gate on a device",
    ),
    (
        "kapel/src/wire_rollback.rs",
        "merge-{name}",
        "product: the folder of one rollback merge",
    ),
    (
        "kapel/src/wire_versions.rs",
        "kapel-release-",
        "product: the folder of one release",
    ),
];

fn starts_statement(before: &str) -> bool {
    let end = before.trim_end();
    end.is_empty() || end.ends_with([';', '{', '}'])
}

fn flagged(text: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let pid = |line: &str| line.contains("process::id");
    let path = |line: &str| line.contains("format!") || line.contains("temp_dir");
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate().filter(|(_, line)| pid(line)) {
        let first = (0..at).rev().find(|&i| starts_statement(lines[i])).map_or(0, |i| i + 1);
        let last = (at..lines.len()).find(|&i| starts_statement(lines[i])).unwrap_or(at);
        if lines[first..=last].iter().any(|line| path(line)) {
            found.push((at + 1, *line));
        }
    }
    found
}

fn sources(folder: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() && path.file_name().is_none_or(|name| name != "target") {
            sources(&path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
    Ok(())
}

#[test]
fn no_test_temp_path_is_named_by_the_process_id() -> Result<(), Box<dyn std::error::Error>> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .ok_or("no crates folder")?;
    let mut files = Vec::new();
    sources(crates, &mut files)?;
    let mut wrong = Vec::new();
    let mut used = vec![false; ALLOWED.len()];
    for file in &files {
        let name = file.strip_prefix(crates)?.to_string_lossy().replace('\\', "/");
        if SKIPPED.contains(&name.as_str()) {
            continue;
        }
        for (number, line) in flagged(&std::fs::read_to_string(file)?) {
            let allowed = ALLOWED
                .iter()
                .position(|(path, part, _)| *path == name && line.contains(part));
            match allowed {
                Some(at) => used[at] = true,
                None => wrong.push(format!(
                    "crates/{name}:{number}: a temp path named by the process id; use {HELPER}"
                )),
            }
        }
    }
    let stale = ALLOWED.iter().zip(&used).filter(|(_, used)| !**used);
    wrong.extend(
        stale.map(|((path, part, _), _)| format!("crates/{path}: the allow-list entry {part:?} matches nothing")),
    );
    assert!(files.len() > SKIPPED.len(), "no sources under {}", crates.display());
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    Ok(())
}

#[test]
fn a_temp_path_named_by_the_process_id_is_flagged() {
    let sample = "let dir = std::env::temp_dir().join(format!(\"x-{}\", std::process::id()));\n";
    assert_eq!(flagged(sample).len(), 1);
    let split = "let name = format!(\n    \"x-{}\",\n    std::process::id()\n);\n";
    assert_eq!(flagged(split), [(3, "    std::process::id()")]);
}

#[test]
fn the_shared_helper_and_a_pid_that_is_no_path_pass() {
    let sample = "let dir = kapel_model::testdir::TestDir::new(\"x\")?;\nassert!(alive(std::process::id()));\n";
    assert!(flagged(sample).is_empty());
}
