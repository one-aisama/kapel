//! The mutation candidates, coverage and judge scripts of the default system for Rust and Python folders.

use kapel_project::fastchecks::Mutants;
use std::path::Path;

/// The script that prints one path:line:change per proposed mutant.
pub const RUST_CANDIDATES: &str = include_str!("../../../templates/default-system/mutants/rust_candidates.sh");

/// The script that prints one path:line per covered line.
pub const RUST_COVERAGE: &str = include_str!("../../../templates/default-system/mutants/rust_coverage.sh");

/// The script that prints one path:line per covered line of a Python folder.
pub const PYTHON_COVERAGE: &str = include_str!("../../../templates/default-system/mutants/python_coverage.sh");

/// The script that prints one path:line per covered line of a TypeScript or JavaScript folder.
pub const TYPESCRIPT_COVERAGE: &str = include_str!("../../../templates/default-system/mutants/typescript_coverage.sh");

/// The script that prints one path:line:change per simple operator swap in a Python folder.
pub const PYTHON_CANDIDATES: &str = include_str!("../../../templates/default-system/mutants/python_candidates.sh");

/// The script that prints one path:line:change per simple operator swap in a TypeScript or JavaScript folder.
pub const TYPESCRIPT_CANDIDATES: &str =
    include_str!("../../../templates/default-system/mutants/typescript_candidates.sh");

/// The script that judges one mutant: non-zero when the tests caught it, 0 when it survived.
pub const RUST_RUN: &str = include_str!("../../../templates/default-system/mutants/rust_run.sh");

/// The script that judges one Python mutant: non-zero when the tests caught it, 0 when it survived.
pub const PYTHON_RUN: &str = include_str!("../../../templates/default-system/mutants/python_run.sh");

/// The script that judges one TypeScript or JavaScript mutant: non-zero when the tests caught it, 0 when it survived.
pub const TYPESCRIPT_RUN: &str = include_str!("../../../templates/default-system/mutants/typescript_run.sh");

/// Whether the folder holds a Python manifest: `pyproject.toml`, `setup.py`, `setup.cfg` or a regular `requirements*.txt`.
fn has_python_manifest(folder: &Path) -> bool {
    let named = ["pyproject.toml", "setup.py", "setup.cfg"]
        .iter()
        .any(|x| folder.join(x).is_file());
    named
        || std::fs::read_dir(folder).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.starts_with("requirements") && name.ends_with(".txt") && e.path().is_file()
            })
        })
}

/// The commands for a folder with a `Cargo.toml`, or else with a Python manifest, or else with a `package.json`, each running a shipped script through bash; `None` for any other folder.
pub fn default_mutants(folder: &Path) -> Option<Mutants> {
    let scripts = if folder.join("Cargo.toml").is_file() {
        [RUST_COVERAGE, RUST_CANDIDATES, RUST_RUN]
    } else if has_python_manifest(folder) {
        [PYTHON_COVERAGE, PYTHON_CANDIDATES, PYTHON_RUN]
    } else if folder.join("package.json").is_file() {
        [TYPESCRIPT_COVERAGE, TYPESCRIPT_CANDIDATES, TYPESCRIPT_RUN]
    } else {
        return None;
    };
    let command = |script: &str| format!("bash -c '{}'", script.replace('\'', "'\\''"));
    Some(Mutants {
        coverage: command(scripts[0]),
        candidates: command(scripts[1]),
        run: command(scripts[2]),
        timeout: 1800,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Runs the script with a fake cargo that prints `body`; returns the exit code, the output and the report.
    fn run(name: &str, body: &str) -> Result<(i32, String, String), String> {
        run_script(RUST_CANDIDATES, name, body)
    }

    /// Runs `script` the same way with the fake cargo.
    fn run_script(script: &str, name: &str, body: &str) -> Result<(i32, String, String), String> {
        let dir = std::env::temp_dir().join(format!("kapel-mutants-{}-{name}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/cargo"), &format!("#!/bin/sh\n{body}\n"))
            .map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/python"), &format!("#!/bin/sh\n{body}\n"))
            .map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/coverage"), &format!("#!/bin/sh\n{body}\n"))
            .map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/npm"), &format!("#!/bin/sh\n{body}\n")).map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/npx"), &format!("#!/bin/sh\n{body}\n")).map_err(|x| x.to_string())?;
        let out = std::process::Command::new("/bin/bash")
            .args(["-c", script])
            .current_dir(&dir)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()))
            .env("KAPEL_TOOL_REPORT", dir.join("report"))
            .output()
            .map_err(|x| x.to_string())?;
        let report = std::fs::read_to_string(dir.join("report")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        Ok((out.status.code().unwrap_or(-1), text, report))
    }

    #[test]
    fn listed_mutants_become_path_line_change_lines() -> Result<(), String> {
        let list = "echo 'src/a.rs:12:5: replace f -> bool with true'\necho 'src/b/c.rs:3:9: replace + with * in g'";
        let (code, out, report) = run("list", list)?;
        let lines = "src/a.rs:12:replace f -> bool with true\nsrc/b/c.rs:3:replace + with * in g\n";
        assert_eq!((code, out.as_str(), report.as_str()), (0, lines, ""));
        Ok(())
    }

    #[test]
    fn a_missing_cargo_mutants_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run("missing", "echo 'error: no such command: mutants' >&2\nexit 101")?;
        assert_eq!(code, 69);
        assert!(out.starts_with("note: "), "{out}");
        assert_eq!(report, "missing-tool: cargo-mutants\n");
        Ok(())
    }

    #[test]
    fn coverage_lists_covered_lines_with_relative_paths() -> Result<(), String> {
        let lcov = "printf 'SF:%s/src/a.rs\\nDA:1,3\\nDA:2,0\\nDA:5,1\\nend_of_record\\nSF:%s/b.rs\\nDA:7,0\\nDA:9,2\\nend_of_record\\n' \"$PWD\" \"$PWD\"";
        let (code, out, report) = run_script(RUST_COVERAGE, "cover", lcov)?;
        assert_eq!(
            (code, out.as_str(), report.as_str()),
            (0, "src/a.rs:1\nsrc/a.rs:5\nb.rs:9\n", "")
        );
        Ok(())
    }

    #[test]
    fn a_missing_cargo_llvm_cov_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run_script(RUST_COVERAGE, "nocov", "exit 101")?;
        assert_eq!(code, 69);
        assert!(out.starts_with("note: "), "{out}");
        assert_eq!(report, "missing-tool: cargo-llvm-cov\n");
        Ok(())
    }

    #[test]
    fn python_coverage_lists_covered_lines_of_own_non_test_files() -> Result<(), String> {
        let lcov = "SF:%s/src/a.py\\nDA:1,3\\nDA:2,0\\nDA:5,1\\nend_of_record\\nSF:b.py\\nDA:9,2\\nend_of_record\\nSF:tests/test_a.py\\nDA:1,1\\nend_of_record\\nSF:src/a_test.py\\nDA:1,1\\nend_of_record\\nSF:conftest.py\\nDA:1,1\\nend_of_record\\nSF:.venv/lib/x.py\\nDA:1,1\\nend_of_record\\nSF:/usr/lib/y.py\\nDA:1,1\\nend_of_record\\n";
        let body = format!(
            "[ \"$1\" = -m ] && shift 2\n[ \"$1\" = --version ] && exit 0\necho \"$*\" >>\"$KAPEL_TOOL_REPORT\"\n[ \"$1\" = run ] && : >\"$COVERAGE_FILE\"\n[ \"$1\" = lcov ] && [ -e \"$COVERAGE_FILE\" ] && printf '{lcov}' \"$PWD\" >\"$3\"\nexit 0"
        );
        let (code, out, report) = run_script(PYTHON_COVERAGE, "pycover", &body)?;
        assert_eq!((code, out.as_str()), (0, "src/a.py:1\nsrc/a.py:5\nb.py:9\n"));
        let calls: Vec<&str> = report.lines().collect();
        assert_eq!(calls.len(), 2, "{report}");
        assert_eq!(calls[0], "run --source=. -m pytest -q");
        assert!(calls[1].starts_with("lcov -o "), "{report}");
        Ok(())
    }

    #[test]
    fn the_module_is_run_by_python_and_the_command_only_when_it_is_not() -> Result<(), String> {
        let calls = "[ \"$1\" = -m ] && shift 2\n[ \"$1\" = --version ] && exit 0\n[ \"$1\" = lcov ] && : >\"$3\"\necho \"${0##*/} $1\" >>\"$KAPEL_TOOL_REPORT\"";
        for (name, broken, used) in [("pymod", "coverage", "python"), ("pycmd", "python", "coverage")] {
            let body = format!("[ \"${{0##*/}}\" = {broken} ] && exit 1\n{calls}");
            let (code, _, report) = run_script(PYTHON_COVERAGE, name, &body)?;
            assert_eq!((code, report), (0, format!("{used} run\n{used} lcov\n")));
        }
        Ok(())
    }

    #[test]
    fn a_missing_coverage_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run_script(PYTHON_COVERAGE, "nopycov", "exit 101")?;
        assert_eq!(code, 69);
        assert!(out.starts_with("note: "), "{out}");
        assert_eq!(report, "missing-tool: coverage\n");
        Ok(())
    }

    #[test]
    fn typescript_coverage_lists_covered_lines_of_own_non_test_files() -> Result<(), String> {
        let lcov = "SF:%s/src/a.ts\\nDA:1,3\\nDA:2,0\\nDA:5,1\\nend_of_record\\nSF:b.jsx\\nDA:9,2\\nend_of_record\\nSF:src/a.test.ts\\nDA:1,1\\nend_of_record\\nSF:x.spec.js\\nDA:1,1\\nend_of_record\\nSF:__tests__/c.ts\\nDA:1,1\\nend_of_record\\nSF:node_modules/m/i.js\\nDA:1,1\\nend_of_record\\nSF:/usr/lib/y.js\\nDA:1,1\\nend_of_record\\nSF:d.css\\nDA:1,1\\nend_of_record\\n";
        let body = format!(
            "[ \"$1\" = --no-install ] && [ \"$3\" = --version ] && exit 0\necho \"$*\" >>\"$KAPEL_TOOL_REPORT\"\nfor a in \"$@\"; do case $a in --reports-dir=*) d=${{a#*=}};; esac; done\nmkdir -p \"$d\"\nprintf '{lcov}' \"$PWD\" >\"$d/lcov.info\"\nexit 3"
        );
        let (code, out, report) = run_script(TYPESCRIPT_COVERAGE, "tscover", &body)?;
        assert_eq!((code, out.as_str()), (0, "src/a.ts:1\nsrc/a.ts:5\nb.jsx:9\n"));
        let call = report.trim_end();
        assert!(
            call.starts_with("--no-install c8 --reporter=lcovonly --reports-dir="),
            "{report}"
        );
        assert!(call.ends_with(" npm test"), "{report}");
        Ok(())
    }

    #[test]
    fn a_c8_on_path_is_called_without_npx() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-mutants-{}-c8path", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).map_err(|x| x.to_string())?;
        let c8 = "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\necho \"$*\" >>\"$KAPEL_TOOL_REPORT\"\nfor a in \"$@\"; do case $a in --reports-dir=*) d=${a#*=};; esac; done\nmkdir -p \"$d\"\nprintf 'SF:a.ts\\nDA:4,1\\n' >\"$d/lcov.info\"\n";
        crate::testdir::write_exec(&dir.join("bin/c8"), c8).map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/npx"), "#!/bin/sh\nexit 101\n").map_err(|x| x.to_string())?;
        crate::testdir::write_exec(&dir.join("bin/npm"), "#!/bin/sh\nexit 0\n").map_err(|x| x.to_string())?;
        let out = std::process::Command::new("/bin/bash")
            .args(["-c", TYPESCRIPT_COVERAGE])
            .current_dir(&dir)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.join("bin").display()))
            .env("KAPEL_TOOL_REPORT", dir.join("report"))
            .output()
            .map_err(|x| x.to_string())?;
        let report = std::fs::read_to_string(dir.join("report")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a.ts:4\n");
        assert!(report.starts_with("--reporter=lcovonly "), "{report}");
        Ok(())
    }

    #[test]
    fn a_missing_c8_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run_script(TYPESCRIPT_COVERAGE, "noc8", "exit 101")?;
        assert_eq!(code, 69);
        assert!(out.starts_with("note: "), "{out}");
        assert_eq!(report, "missing-tool: c8\n");
        Ok(())
    }

    #[test]
    fn python_candidates_list_each_swap_once_with_its_line() -> Result<(), String> {
        let a = "x = a == b\\nif a < b and c:\\n    y = 1\\nz = \"==\"  # a != b\\nok = True\\nn = a + 1 - 2\\nf(x) -> int\\nif a != b or c <= d or e >= f or g > h:\\n    return False\\nm = a + b + c\\n";
        let script = format!(
            "mkdir -p src tests\nprintf '{a}' >src/a.py\nprintf 'x = a == b\\n' >tests/t.py\nprintf 'x = a == b\\n' >test_b.py\n{PYTHON_CANDIDATES}"
        );
        let (code, out, _) = run_script(&script, "pycand", "exit 0")?;
        let want = "src/a.py:1:== -> !=\nsrc/a.py:2:< -> >=\nsrc/a.py:2:and -> or\nsrc/a.py:5:True -> False\nsrc/a.py:6:+ -> -\nsrc/a.py:6:- -> +\nsrc/a.py:8:!= -> ==\nsrc/a.py:8:<= -> >\nsrc/a.py:8:>= -> <\nsrc/a.py:8:> -> <=\nsrc/a.py:8:or -> and\nsrc/a.py:9:False -> True\nsrc/a.py:10:+ -> -\n";
        assert_eq!((code, out.as_str()), (0, want));
        Ok(())
    }

    #[test]
    fn python_candidates_give_nothing_for_test_files_and_untouched_lines() -> Result<(), String> {
        let script = format!(
            "mkdir -p tests\nprintf 'x = a == b\\n' >tests/t.py\nprintf 'x = a == b\\n' >a_test.py\nprintf 'x = 1\\n' >c.py\n{PYTHON_CANDIDATES}"
        );
        assert_eq!(run_script(&script, "pynone", "exit 0")?.1, "");
        Ok(())
    }

    #[test]
    fn typescript_candidates_list_each_swap_once_with_its_line() -> Result<(), String> {
        let a = "x = a === b;\\nif (a < b && c) {}\\nconst s = \"===\" + `a > b`; // a !== b\\nok = true;\\nconst f = (x) => x + 1 - 2;\\nif (a !== b || c >= d) y++;\\nif (a > b) m = a + b + c;\\nif (n <= 0) f = false;\\n";
        let script = format!(
            "mkdir -p src tests node_modules/m\nprintf '{a}' >src/a.ts\nprintf 'x = a === b;\\n' >tests/t.js\nprintf 'x = a === b;\\n' >b.spec.ts\nprintf 'x = a === b;\\n' >node_modules/m/i.js\n{TYPESCRIPT_CANDIDATES}"
        );
        let (code, out, _) = run_script(&script, "tscand", "exit 0")?;
        let want = "src/a.ts:1:=== -> !==\nsrc/a.ts:2:< -> >=\nsrc/a.ts:2:&& -> ||\nsrc/a.ts:3:+ -> -\nsrc/a.ts:4:true -> false\nsrc/a.ts:5:+ -> -\nsrc/a.ts:5:- -> +\nsrc/a.ts:6:!== -> ===\nsrc/a.ts:6:>= -> <\nsrc/a.ts:6:|| -> &&\nsrc/a.ts:7:> -> <=\nsrc/a.ts:7:+ -> -\nsrc/a.ts:8:<= -> >\nsrc/a.ts:8:false -> true\n";
        assert_eq!((code, out.as_str()), (0, want));
        Ok(())
    }

    #[test]
    fn typescript_candidates_give_nothing_for_test_files_and_untouched_lines() -> Result<(), String> {
        let script = format!(
            "mkdir -p __tests__\nprintf 'x = a === b;\\n' >__tests__/t.ts\nprintf 'x = a === b;\\n' >a.test.js\nprintf 'x = 1;\\n' >c.jsx\n{TYPESCRIPT_CANDIDATES}"
        );
        assert_eq!(run_script(&script, "tsnone", "exit 0")?.1, "");
        Ok(())
    }

    #[test]
    fn typescript_candidates_skip_generics_jsx_and_jsdoc() -> Result<(), String> {
        let a = "const m: Map<string, number> = new Map();\\nconst [s, t] = useState<boolean>(x);\\nconst e = <div data-testid=\"a\" className={c}>hi</div>;\\n/**\\n * a + b - c < d\\n */\\n/* a - b */ ok = 1;\\nif (a < b) y = 1;\\n";
        let script = format!("mkdir -p src\nprintf '{a}' >src/g.tsx\n{TYPESCRIPT_CANDIDATES}");
        assert_eq!(run_script(&script, "tsskip", "exit 0")?.1, "src/g.tsx:8:< -> >=\n");
        Ok(())
    }

    /// Runs the judge on one mutant; the fake cargo answers `--version` with 0 and `mutants` with `body`.
    fn judge(name: &str, body: &str) -> Result<(i32, String), String> {
        let fake = format!("[ \"$2\" = --version ] && exit 0\nprintf '%s\\n' \"$*\" >>\"$KAPEL_TOOL_REPORT\"\n{body}");
        let script = format!(
            "KAPEL_MUTANT_PATH=src/a.rs KAPEL_MUTANT_LINE=12 KAPEL_MUTANT_CHANGE='replace f -> Result<(), E> with Ok(())'\n{RUST_RUN}"
        );
        let (code, _, report) = run_script(&script, name, &fake)?;
        Ok((code, report))
    }

    #[test]
    fn a_killed_mutant_gives_non_zero_and_a_survivor_gives_0() -> Result<(), String> {
        let (code, args) = judge("killed", "exit 0")?;
        let re = r"^src\/a\.rs:12:[0-9]+: replace f -> Result<\(\), E> with Ok\(\(\)\)$";
        assert_eq!((code, args), (1, format!("mutants --file src/a.rs --re {re}\n")));
        assert_eq!(judge("survived", "exit 2")?.0, 0);
        assert_eq!(judge("broken", "exit 4")?.0, 1);
        Ok(())
    }

    #[test]
    fn a_missing_cargo_mutants_in_the_judge_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run_script(RUST_RUN, "nojudge", "exit 101")?;
        let text = format!("{out}{report}");
        assert_eq!(code, 69);
        assert!(text.ends_with("missing-tool: cargo-mutants\n"), "{text}");
        Ok(())
    }

    #[test]
    fn a_python_judge_applies_the_swap_and_restores_the_file() -> Result<(), String> {
        let fake = "[ \"$3\" = --version ] && exit 0\ncat src/a.py >>\"$KAPEL_TOOL_REPORT\"\necho \"$* $PYTHONDONTWRITEBYTECODE\" >>\"$KAPEL_TOOL_REPORT\"\nexit $CODE";
        let run_with = |code: i32| {
            let script = format!(
                "mkdir -p src\nexport CODE={code}\nprintf 'a = 1\\nx = a == b == c\\n' >src/a.py\nKAPEL_MUTANT_PATH=src/a.py KAPEL_MUTANT_LINE=2 KAPEL_MUTANT_CHANGE='== -> !='\n(\n{PYTHON_RUN}\n)\nstatus=$?\ncat src/a.py >>\"$KAPEL_TOOL_REPORT\"\nexit $status"
            );
            run_script(&script, &format!("pyrun{code}"), fake)
        };
        let seen = "a = 1\nx = a != b == c\n-m pytest -x -q 1\na = 1\nx = a == b == c\n";
        let (killed, _, report) = run_with(1)?;
        assert_eq!((killed, report.as_str()), (1, seen));
        let (survived, _, report) = run_with(0)?;
        assert_eq!((survived, report.as_str()), (0, seen));
        Ok(())
    }

    #[test]
    fn a_python_judge_swaps_the_spot_the_candidates_list_names() -> Result<(), String> {
        let cases = [
            ("for x in a or b:", "or -> and", "for x in a and b:"),
            ("if a <= b or c < d:", "< -> >=", "if a <= b or c >= d:"),
            (
                "def f(x) -> int: return x - 1  # a - b",
                "- -> +",
                "def f(x) -> int: return x + 1  # a - b",
            ),
            ("s = \"a or b\" + c or d", "or -> and", "s = \"a or b\" + c and d"),
        ];
        for (i, (line, change, want)) in cases.iter().enumerate() {
            let script = format!(
                "printf '%s\\n' \"$LINE\" >a.py\nKAPEL_MUTANT_PATH=a.py KAPEL_MUTANT_LINE=1 KAPEL_MUTANT_CHANGE='{change}'\n(\n{PYTHON_RUN}\n)\ncat a.py >>\"$KAPEL_TOOL_REPORT\"\nexit 0"
            );
            let fake = "[ \"$3\" = --version ] && exit 0\ncat a.py >>\"$KAPEL_TOOL_REPORT\"\nexit 1";
            let (_, _, report) = run_script(&format!("LINE='{line}'\n{script}"), &format!("pyswap{i}"), fake)?;
            assert_eq!(report, format!("{want}\n{line}\n"), "{change}");
        }
        Ok(())
    }

    #[test]
    fn a_python_judge_without_the_swap_on_the_line_gives_no_verdict() -> Result<(), String> {
        let script = "printf 'x = \"a or b\"\\n' >a.py\nKAPEL_MUTANT_PATH=a.py KAPEL_MUTANT_LINE=1 KAPEL_MUTANT_CHANGE='or -> and'\n";
        let fake = "[ \"$3\" = --version ] && exit 0\nexit 1";
        assert_eq!(run_script(&format!("{script}{PYTHON_RUN}"), "pynoswap", fake)?.0, 2);
        Ok(())
    }

    #[test]
    fn a_missing_pytest_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run_script(PYTHON_RUN, "nopytest", "exit 101")?;
        assert_eq!(code, 69);
        assert!(out.starts_with("note: "), "{out}");
        assert_eq!(report, "missing-tool: pytest\n");
        Ok(())
    }

    #[test]
    fn a_typescript_judge_applies_the_swap_restores_the_file_and_judges_by_the_tests() -> Result<(), String> {
        let fake = "[ \"$1\" = --version ] && exit 0\ncat a.ts >>\"$KAPEL_TOOL_REPORT\"\necho \"$*\" >>\"$KAPEL_TOOL_REPORT\"\nexit $CODE";
        let run_with = |code: i32| {
            let script = format!(
                "export CODE={code}\nprintf 'a = 1\\nx = a === b === c\\n' >a.ts\nKAPEL_MUTANT_PATH=a.ts KAPEL_MUTANT_LINE=2 KAPEL_MUTANT_CHANGE='=== -> !=='\n(\n{TYPESCRIPT_RUN}\n)\nstatus=$?\ncat a.ts >>\"$KAPEL_TOOL_REPORT\"\nexit $status"
            );
            run_script(&script, &format!("tsrun{code}"), fake)
        };
        let seen = "a = 1\nx = a !== b === c\ntest\na = 1\nx = a === b === c\n";
        let (killed, _, report) = run_with(1)?;
        assert_eq!((killed, report.as_str()), (1, seen));
        let (survived, _, report) = run_with(0)?;
        assert_eq!((survived, report.as_str()), (0, seen));
        Ok(())
    }

    #[test]
    fn a_typescript_judge_swaps_the_spot_the_candidates_list_names() -> Result<(), String> {
        let cases = [
            ("for (;a && b;) {", "&& -> ||", "for (;a || b;) {"),
            ("if (a <= b && c < d) {", "< -> >=", "if (a <= b && c >= d) {"),
            (
                "const f = (x) => x - 1; // a - b",
                "- -> +",
                "const f = (x) => x + 1; // a - b",
            ),
            (
                "const s = `a && b` + c && d;",
                "&& -> ||",
                "const s = `a && b` + c || d;",
            ),
        ];
        for (i, (line, change, want)) in cases.iter().enumerate() {
            let script = format!(
                "printf '%s\\n' \"$LINE\" >a.ts\nKAPEL_MUTANT_PATH=a.ts KAPEL_MUTANT_LINE=1 KAPEL_MUTANT_CHANGE='{change}'\n(\n{TYPESCRIPT_RUN}\n)\ncat a.ts >>\"$KAPEL_TOOL_REPORT\"\nexit 0"
            );
            let fake = "[ \"$1\" = --version ] && exit 0\ncat a.ts >>\"$KAPEL_TOOL_REPORT\"\nexit 1";
            let (_, _, report) = run_script(&format!("LINE='{line}'\n{script}"), &format!("tsswap{i}"), fake)?;
            assert_eq!(report, format!("{want}\n{line}\n"), "{change}");
        }
        Ok(())
    }

    #[test]
    fn a_typescript_judge_without_the_swap_on_the_line_gives_no_verdict() -> Result<(), String> {
        let script = "printf 'x = \"a && b\"\\n' >a.ts\nKAPEL_MUTANT_PATH=a.ts KAPEL_MUTANT_LINE=1 KAPEL_MUTANT_CHANGE='&& -> ||'\n";
        let fake = "[ \"$1\" = --version ] && exit 0\nexit 1";
        assert_eq!(run_script(&format!("{script}{TYPESCRIPT_RUN}"), "tsnoswap", fake)?.0, 2);
        Ok(())
    }

    #[test]
    fn a_missing_npm_gives_exit_69_and_the_report_line() -> Result<(), String> {
        let (code, out, report) = run_script(TYPESCRIPT_RUN, "nonpm", "exit 101")?;
        assert_eq!(code, 69);
        assert!(out.starts_with("note: "), "{out}");
        assert_eq!(report, "missing-tool: npm\n");
        Ok(())
    }

    #[test]
    fn a_cargo_folder_gives_the_three_quoted_commands() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-defmut-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        std::fs::write(dir.join("Cargo.toml"), "").map_err(|x| x.to_string())?;
        let found = default_mutants(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        let mutants = found.ok_or("no commands")?;
        for (command, script) in [
            (&mutants.coverage, RUST_COVERAGE),
            (&mutants.candidates, RUST_CANDIDATES),
            (&mutants.run, RUST_RUN),
        ] {
            assert_eq!(command, &format!("bash -c '{}'", script.replace('\'', "'\\''")));
        }
        assert_eq!(mutants.timeout, 1800);
        Ok(())
    }

    /// The default commands of a fresh folder holding the named files.
    fn commands_for(name: &str, files: &[&str]) -> Result<Option<Mutants>, String> {
        let dir = std::env::temp_dir().join(format!("kapel-defmut-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        for file in files {
            std::fs::write(dir.join(file), "").map_err(|x| x.to_string())?;
        }
        let found = default_mutants(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(found)
    }

    #[test]
    fn each_python_manifest_gives_the_python_commands() -> Result<(), String> {
        for (i, file) in ["pyproject.toml", "setup.py", "setup.cfg", "requirements-dev.txt"]
            .iter()
            .enumerate()
        {
            let mutants = commands_for(&format!("py{i}"), &[file])?.ok_or("no commands")?;
            assert_eq!(
                mutants.coverage,
                format!("bash -c '{}'", PYTHON_COVERAGE.replace('\'', "'\\''"))
            );
            assert_eq!(
                mutants.candidates,
                format!("bash -c '{}'", PYTHON_CANDIDATES.replace('\'', "'\\''"))
            );
            assert_eq!(mutants.run, format!("bash -c '{}'", PYTHON_RUN.replace('\'', "'\\''")));
            assert_eq!(mutants.timeout, 1800);
        }
        Ok(())
    }

    #[test]
    fn a_cargo_toml_beside_a_python_manifest_keeps_the_rust_commands() -> Result<(), String> {
        let mutants = commands_for("both", &["Cargo.toml", "pyproject.toml"])?.ok_or("no commands")?;
        assert_eq!(mutants.run, format!("bash -c '{}'", RUST_RUN.replace('\'', "'\\''")));
        Ok(())
    }

    #[test]
    fn a_package_json_folder_gives_the_typescript_commands() -> Result<(), String> {
        let mutants = commands_for("ts", &["package.json"])?.ok_or("no commands")?;
        let quoted = |script: &str| format!("bash -c '{}'", script.replace('\'', "'\\''"));
        assert_eq!(mutants.coverage, quoted(TYPESCRIPT_COVERAGE));
        assert_eq!(mutants.candidates, quoted(TYPESCRIPT_CANDIDATES));
        assert_eq!(mutants.run, quoted(TYPESCRIPT_RUN));
        assert_eq!(mutants.timeout, 1800);
        Ok(())
    }

    #[test]
    fn a_python_manifest_beside_a_package_json_keeps_the_python_commands() -> Result<(), String> {
        let mutants = commands_for("pyts", &["package.json", "pyproject.toml"])?.ok_or("no commands")?;
        assert_eq!(mutants.run, format!("bash -c '{}'", PYTHON_RUN.replace('\'', "'\\''")));
        Ok(())
    }

    #[test]
    fn an_empty_folder_gives_none() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("kapel-defmut-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
        let found = default_mutants(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(found.is_none());
        Ok(())
    }
}
