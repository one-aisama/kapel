"""Tests of the bootstrap BM tools in a throw-away git repository: journal, commit-keyed results, merge rules."""
import os
import subprocess
import tempfile
import unittest
from unittest import mock

from tools.bmboot import codemap, config, gate, journal, merge, rerun, store


def git(*a):
    return subprocess.run(["git", *a], capture_output=True, text=True, check=True).stdout.strip()


class Repo(unittest.TestCase):
    def setUp(self):
        self.old = os.getcwd()
        self.tmp = tempfile.TemporaryDirectory()
        os.chdir(self.tmp.name)
        os.environ.pop("BM_STATE", None)
        git("init", "-q", "-b", "main")
        git("config", "user.email", "t@t")
        git("config", "user.name", "t")
        open(".gitignore", "w").write(".bm/\n")
        codemap.run()
        git("add", "-A")
        git("commit", "-q", "-m", "base")

    def tearDown(self):
        os.environ.pop("BM_CONFIG", None)
        os.chdir(self.old)
        self.tmp.cleanup()

    def unit_branch(self, name="U-001", text="x"):
        git("checkout", "-q", "-b", f"unit/{name}")
        open("f.txt", "w").write(text)
        git("add", "-A")
        git("commit", "-q", "-m", name)
        head = git("rev-parse", "HEAD")
        git("checkout", "-q", "main")
        return head

    def test_journal_appends_with_time_and_status(self):
        journal.append("status", unit="U-1", status="running")
        evs = journal.read("status", "U-1")
        self.assertEqual(len(evs), 1)
        self.assertRegex(evs[0]["ts"], r"^\d{4}-\d\d-\d\dT")
        self.assertEqual(journal.unit_status("U-1"), "running")
        self.assertEqual(journal.unit_status("U-2"), "in_list")

    def test_result_counts_only_for_its_commit(self):
        store.write("gates", "aaa", {"outcome": "green"})
        self.assertEqual(store.read("gates", "aaa")["outcome"], "green")
        self.assertIsNone(store.read("gates", "bbb"))

    def test_new_result_keeps_the_earlier_one(self):
        store.write("gates", "aaa", {"outcome": "red", "tail": "failed"})
        store.write("gates", "aaa", {"outcome": "green"})
        r = store.read("gates", "aaa")
        self.assertEqual(r["outcome"], "green")
        self.assertEqual([e["outcome"] for e in r["earlier"]], ["red"])
        self.assertEqual(r["earlier"][0]["tail"], "failed")

    def test_gate_red_when_the_same_commit_flips(self):
        head = git("rev-parse", "HEAD")
        os.makedirs("tools", exist_ok=True)
        open("tools/x", "w").write("gate")
        git("add", "-A")
        git("commit", "-q", "-m", "tools")
        head = git("rev-parse", "HEAD")
        gv = git("rev-parse", "HEAD:tools")
        store.write("gates", head, {"outcome": "red", "gate": "older-gate"})
        with mock.patch.object(gate, "steps", lambda check: [("empty", lambda: (0, ""), False)]), \
                mock.patch.object(gate.plan, "unit", lambda u: {}), mock.patch.object(gate.plan, "settings", dict):
            self.assertEqual(gate.run("U-001")[0], "green")  # an older gate's red is not compared
        store.write("gates", head, {"outcome": "red", "gate": gv})
        with mock.patch.object(gate, "steps", lambda check: [("empty", lambda: (0, ""), False)]), \
                mock.patch.object(gate.plan, "unit", lambda u: {}), mock.patch.object(gate.plan, "settings", dict):
            outcome, res = gate.run("U-001")
        self.assertEqual(outcome, "red")
        self.assertIn("one commit one outcome", [r["name"] for r in res])

    def test_undeclared_module_is_red(self):
        os.makedirs("crates/k/src", exist_ok=True)
        open("crates/k/src/lib.rs", "w").write("mod a;\n")
        open("crates/k/src/a.rs", "w").write("fn a() {}\n")
        open("crates/k/src/b.rs", "w").write("fn b() {}\n")
        git("add", "-A")
        code, tail = gate.modules_check()
        self.assertEqual(code, 1)
        self.assertIn("crates/k/src/b.rs", tail)
        self.assertNotIn("a.rs", tail)
        open("crates/k/src/lib.rs", "w").write("mod a;\npub mod b;\n")
        self.assertEqual(gate.modules_check()[0], 0)

    def test_size_counts_code_not_comments_or_blank_lines(self):
        base = git("rev-parse", "HEAD")
        open("a.rs", "w").write("//! purpose\n\n/// doc\nfn a() {}\n// note\nfn b() {}\n")
        git("add", "-A")
        git("commit", "-q", "-m", "rs")
        self.assertEqual(gate.code_lines_added(base), 2)

    def test_format_skip_is_counted(self):
        base = git("rev-parse", "HEAD")
        open("b.rs", "w").write("//! purpose\n#[rustfmt::skip]\nfn a() { let x = 1; let y = 2; }\n")
        git("add", "-A")
        git("commit", "-q", "-m", "rs")
        self.assertEqual(gate.format_skips_added(base), 1)

    def test_review_fail_adds_the_fix_tolerance(self):
        base = gate.size_limit_of("U-001", {})
        journal.append("review", unit="U-001", verdict="fail", who="reviewer")
        self.assertEqual(gate.size_limit_of("U-001", {}), base + 20)

    def test_merge_refused_without_gate_or_verdict(self):
        head = self.unit_branch()
        self.assertEqual(merge.run("U-001")[0], "refused")
        store.write("gates", head, {"outcome": "green"})
        self.assertEqual(merge.run("U-001")[0], "refused")
        self.assertEqual(git("rev-parse", "main"), git("rev-parse", "HEAD"))

    def test_merge_green_sets_done(self):
        head = self.unit_branch()
        store.write("gates", head, {"outcome": "green"})
        store.write("verdicts", head, {"verdict": "pass"})
        outcome, _ = merge.run("U-001")
        self.assertEqual(outcome, "green")
        self.assertEqual(journal.unit_status("U-001"), "done")
        self.assertTrue(os.path.exists("f.txt"))

    def test_merge_regenerates_conflicting_code_map(self):
        for name, txt in (("U-001", "a"), ("U-002", "b")):
            git("checkout", "-q", "-b", f"unit/{name}", "main")
            os.makedirs("crates/x/src/bin", exist_ok=True)
            open(f"crates/x/src/bin/{name.lower().replace('-', '')}.rs", "w").write(f"//! module {txt}\n")
            codemap.run()
            git("add", "-A")
            git("commit", "-q", "-m", name)
            head = git("rev-parse", "HEAD")
            store.write("gates", head, {"outcome": "green"})
            store.write("verdicts", head, {"verdict": "pass"})
            git("checkout", "-q", "main")
        self.assertEqual(merge.run("U-001")[0], "green")
        self.assertEqual(merge.run("U-002")[0], "green")
        self.assertIn("module b", open("docs/code-map.md").read())
        self.assertIn("module a", open("docs/code-map.md").read())

    def approved(self, name, path, text):
        """A running unit branch from main with one file, a green gate and a pass verdict on its head."""
        git("checkout", "-q", "-b", f"unit/{name}", "main")
        open(path, "w").write(text)
        git("add", "-A")
        git("commit", "-q", "-m", name)
        head = git("rev-parse", "HEAD")
        store.write("gates", head, {"outcome": "green"})
        store.write("verdicts", head, {"verdict": "pass"})
        journal.append("status", unit=name, status="running")
        git("checkout", "-q", "main")
        return head

    def test_merge_of_a_done_unit_does_nothing(self):
        self.approved("U-001", "a.txt", "a")
        journal.append("status", unit="U-001", status="done")
        main = git("rev-parse", "main")
        self.assertEqual(merge.run("U-001"), ("green", "already done"))
        self.assertEqual(git("rev-parse", "main"), main)

    def test_batch_of_two_is_merged_with_one_full_run(self):
        self.approved("U-001", "a.txt", "a")
        self.approved("U-002", "b.txt", "b")
        real = gate.run
        with mock.patch.object(gate, "run", side_effect=real) as g:
            outcome, why = merge.run("U-001")
        self.assertEqual(outcome, "green", why)
        self.assertEqual(g.call_count, 1)
        self.assertEqual(journal.unit_status("U-001"), "done")
        self.assertEqual(journal.unit_status("U-002"), "done")
        commits = {e["unit"]: e["commit"] for e in journal.read("merge")}
        self.assertNotEqual(commits["U-001"], commits["U-002"])
        self.assertEqual(git("log", "-1", "--format=%s", commits["U-002"]), "Merge U-002")
        self.assertTrue(os.path.exists("a.txt") and os.path.exists("b.txt"))
        self.assertEqual(merge.run("U-002"), ("green", "already done"))

    def test_conflicting_extra_unit_is_left_out(self):
        self.approved("U-001", "a.txt", "a")
        self.approved("U-002", "a.txt", "other")
        self.approved("U-003", "c.txt", "c")
        outcome, why = merge.run("U-001")
        self.assertEqual(outcome, "green", why)
        self.assertEqual(journal.unit_status("U-001"), "done")
        self.assertEqual(journal.unit_status("U-002"), "running")
        self.assertEqual(journal.unit_status("U-003"), "done")
        self.assertEqual(open("a.txt").read(), "a")

    def test_a_conflicting_unit_takes_no_place_in_the_batch(self):
        self.approved("U-001", "a.txt", "a")
        self.approved("U-002", "a.txt", "other")
        self.approved("U-003", "c.txt", "c")
        self.approved("U-004", "d.txt", "d")
        outcome, why = merge.run("U-001", batch_size=2)
        self.assertEqual(outcome, "green", why)
        self.assertEqual([journal.unit_status(f"U-00{i}") for i in (1, 2, 3, 4)], ["done", "running", "done", "running"])

    def test_a_unit_left_out_of_a_red_batch_is_not_a_suspect(self):
        self.approved("U-001", "a.txt", "a")
        left_out = self.approved("U-002", "a.txt", "other")
        self.approved("U-003", "c.txt", "c")
        with mock.patch.object(gate, "run", return_value=("red", [])):
            merge.run("U-001")
        self.assertNotIn(left_out, [h for e in journal.read("merge_suspect") for h in e["heads"]])

    def test_one_of_several_rides_again_until_a_second_red_batch(self):
        journal.append("merge_suspect", unit="U-001", heads=["a", "b"], points=1)
        self.assertEqual(merge.suspects(), set())
        journal.append("merge_suspect", unit="U-002", heads=["b", "c"], points=1)
        self.assertEqual(merge.suspects(), {"b"})
        journal.append("merge_suspect", unit="U-003", heads=["d"], points=2)
        self.assertEqual(merge.suspects(), {"b", "d"})

    def test_merge_commit_carries_formatted_code(self):
        os.makedirs("src", exist_ok=True)
        open("Cargo.toml", "w").write('[package]\nname = "t"\nversion = "0.1.0"\nedition = "2021"\n')
        for f, text in (("src/lib.rs", "mod a;\n"), ("src/a.rs", ""), ("src/b.rs", "")):
            open(f, "w").write(text)
        git("add", "-A")
        git("commit", "-q", "-m", "crate")
        self.approved("U-001", "src/lib.rs", "mod b;\nmod a;\n")
        with mock.patch.object(gate, "run", return_value=("green", [])):
            outcome, why = merge.run("U-001")
        self.assertEqual(outcome, "green", why)
        self.assertEqual(open("src/lib.rs").read(), "mod a;\nmod b;\n")
        self.assertEqual(git("log", "-1", "--format=%s"), "Merge U-001")
        self.assertEqual(len(git("log", "-1", "--format=%P").split()), 2)

    def test_windows_lint_runs_only_for_changed_system_dependent_code(self):
        os.makedirs("crates/k/src", exist_ok=True)
        for f, text in (("plain", "fn a() {}\n"), ("sys", "#[cfg(unix)]\nfn a() {}\n"), ("test", "#[cfg(test)]\nmod t {}\n")):
            with open(f"crates/k/src/{f}.rs", "w") as fh:
                fh.write(text)
        self.assertIsNone(gate.windows_lint(["crates/k/src/plain.rs", "crates/k/src/test.rs", "crates/k/src/gone.rs"]))
        self.assertIn(" -p k ", gate.windows_lint(["crates/k/src/sys.rs", "crates/k/src/plain.rs"]))

    def test_the_gate_tests_the_changed_crates_and_those_that_use_them(self):
        with open("Cargo.toml", "w") as fh:
            fh.write('[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n')
        for name, deps in (("low", ""), ("mid", 'low = { path = "../low" }'), ("top", 'mid = { path = "../mid" }'), ("alone", "")):
            os.makedirs(f"crates/{name}/src")
            with open(f"crates/{name}/Cargo.toml", "w") as fh:
                fh.write(f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\n{deps}\n')
            open(f"crates/{name}/src/lib.rs", "w").close()
        f = gate.affected_tests
        self.assertEqual(f(["crates/mid/src/lib.rs", "docs/code-map.md"], "cargo test -p mid"), "cargo test -p mid -p top")
        self.assertEqual(f(["crates/top/src/lib.rs"], "cargo test -p alone"), "cargo test -p alone -p top")
        self.assertEqual(f(["crates/low/src/lib.rs"], None), "cargo test -p low -p mid -p top")
        self.assertIsNone(f(["crates/top/src/lib.rs", "Cargo.lock"], None))
        self.assertIsNone(f(["docs/code-map.md"], None))

    def test_merge_leaves_out_only_checks_the_full_run_repeats(self):
        for c in ("cargo test -p a", "cargo test -p a -p b name", "cargo test -p a --test view", "cargo test -p a --lib stop"):
            self.assertTrue(merge.repeated(c), c)
        for c in ("cargo build -p a --examples", "cargo test -p a -- --ignored", "cargo test -p a --features x", "python3 x.py",
                  "cargo test -p a --test view && python3 x.py"):
            self.assertFalse(merge.repeated(c), c)

    def test_red_batch_falls_back_to_the_unit_alone(self):
        self.approved("U-001", "a.txt", "a")
        self.approved("U-002", "b.txt", "b")
        real = gate.run

        def red_with_b(*a, **k):
            if os.path.exists("b.txt"):
                return "red", []
            return real(*a, **k)
        with mock.patch.object(gate, "run", side_effect=red_with_b) as g:
            outcome, why = merge.run("U-001")
        self.assertEqual(outcome, "green", why)
        self.assertEqual(g.call_count, 2)
        self.assertEqual(journal.unit_status("U-001"), "done")
        self.assertEqual(journal.unit_status("U-002"), "running")
        self.assertFalse(os.path.exists("b.txt"))
        self.assertEqual(journal.read("merge_batch")[0]["outcome"], "red")
        # the unit that broke the batch does not ride in the next one
        self.approved("U-003", "c.txt", "c")
        with mock.patch.object(gate, "run", side_effect=red_with_b) as g:
            outcome, why = merge.run("U-003")
        self.assertEqual((outcome, g.call_count), ("green", 1), why)
        self.assertEqual(journal.unit_status("U-002"), "running")

    def test_a_unit_red_alone_leaves_the_others_of_its_batch_free(self):
        head = self.approved("U-001", "a.txt", "a")
        self.approved("U-002", "b.txt", "b")
        self.approved("U-003", "c.txt", "c")
        with mock.patch.object(gate, "run", return_value=("red", [])):
            self.assertEqual(merge.run("U-001")[0], "red")
        self.assertEqual(merge.suspects(), {head})

    def full_run(self, first, second=(0, ["test a::flaky ... ok"]), other=0):
        """Merge U-001 with a stubbed test step; returns the merge result and the commands run."""
        ran = []

        def fake(cmd, heavy=False, secs=600, tries=15, pause=20, full=None):
            ran.append(cmd)
            code, lines = second if "--exact" in cmd else first if cmd.startswith("cargo") else (other, [])
            if full is not None:
                full[:] = lines
            return code, "\n".join(lines)
        steps = [("tests", "cargo test --workspace", True), ("lint", "lint", True)]
        with mock.patch.object(gate, "sh", fake), mock.patch.object(gate, "steps", lambda check: list(steps)):
            return merge.run("U-001"), ran

    RED_RUN = (101, ["test a::flaky ... FAILED", "test a::fine ... ok",
                     "test result: FAILED. 1 passed; 1 failed; 0 ignored",
                     "error: test failed (exit 101), to rerun pass `-p a --lib`"])

    def test_flaky_test_is_run_again_and_the_batch_merges(self):
        self.approved("U-001", "a.txt", "a")
        self.approved("U-002", "b.txt", "b")
        (outcome, why), ran = self.full_run(self.RED_RUN)
        self.assertEqual(outcome, "green", why)
        self.assertIn("flaky: a::flaky", why)
        self.assertEqual(ran[0], "cargo test --workspace --no-fail-fast")
        self.assertEqual(ran[-1], rerun.command(["a::flaky"]))
        self.assertEqual(journal.unit_status("U-002"), "done")
        event, = journal.read("flaky_test")
        self.assertEqual((event["unit"], event["tests"]), ("U-001", ["a::flaky"]))
        self.assertEqual(event["commit"], journal.read("merge_batch")[0]["commit"])

    def test_a_test_that_fails_again_keeps_the_merge_red(self):
        self.approved("U-001", "a.txt", "a")
        main = git("rev-parse", "main")
        (outcome, _), ran = self.full_run(self.RED_RUN, second=(101, ["test a::flaky ... FAILED"]))
        self.assertEqual((outcome, git("rev-parse", "main")), ("red", main))
        self.assertEqual(len([c for c in ran if "--exact" in c]), 1)
        self.assertEqual(journal.read("flaky_test"), [])

    def test_a_second_run_that_ran_nothing_is_red(self):
        self.approved("U-001", "a.txt", "a")
        (outcome, _), _ = self.full_run(self.RED_RUN, second=(0, ["running 0 tests"]))
        self.assertEqual(outcome, "red")

    def test_no_second_run_when_another_step_is_red(self):
        self.approved("U-001", "a.txt", "a")
        (outcome, _), ran = self.full_run(self.RED_RUN, other=1)
        self.assertEqual(outcome, "red")
        self.assertFalse([c for c in ran if "--exact" in c])

    def test_failed_names_are_read_only_when_they_explain_the_whole_red_run(self):
        code, lines = self.RED_RUN
        self.assertEqual(rerun.failed_tests(code, lines), ["a::flaky"])
        crash = "error: test failed (exit -6), to rerun pass `-p a --test crash`"
        self.assertEqual(rerun.failed_tests(code, [*lines, crash]), [])
        doctest = ["test src/lib.rs - f (line 1) ... FAILED", "test result: FAILED. 0 passed; 1 failed; 0 ignored",
                   "error: test failed, to rerun pass `--doc`"]
        self.assertEqual(rerun.failed_tests(code, [*lines, *doctest]), [])
        self.assertEqual(rerun.failed_tests(1, lines), [])
        self.assertEqual(rerun.failed_tests(code, ["error: could not compile"]), [])

    def test_gate_red_on_uncommitted_changes(self):
        open("dirty.txt", "w").write("x")
        outcome, res = gate.run("U-009")
        self.assertEqual(outcome, "red")
        self.assertEqual(res[0]["name"], "all committed")

    def commit_file(self, path, text):
        os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        git("add", "-A")
        git("commit", "-q", "-m", "add " + path)

    def test_clean_flags_cyrillic_outside_locales(self):
        self.commit_file("notes.txt", "hello " + chr(0x434) + chr(0x430) + "\n")
        code, tail = gate.clean_check()
        self.assertEqual(code, 1)
        self.assertIn("notes.txt:1", tail)

    def test_clean_allows_cyrillic_in_locales(self):
        self.commit_file("locales/ru.toml", "a = '" + chr(0x434) + chr(0x430) + "'\n")
        self.assertEqual(gate.clean_check()[0], 0)

    def test_clean_flags_ipv4_but_not_loopback(self):
        self.commit_file("a.txt", "host 127.0.0.1 and 0.0.0.0 are fine\n")
        self.assertEqual(gate.clean_check()[0], 0)
        self.commit_file("b.txt", "\nserver at " + ".".join(["10", "1", "2", "3"]) + "\n")
        code, tail = gate.clean_check()
        self.assertEqual(code, 1)
        self.assertIn("b.txt:2", tail)

    def test_clean_flags_forbidden_word_from_config(self):
        cfg = os.path.join(self.tmp.name, "cfg.toml")
        with open(cfg, "w") as f:
            f.write('forbidden_words = ["Secretword"]\n')
        os.environ["BM_CONFIG"] = cfg
        self.commit_file("c.txt", "a SECRETWORD here\n")
        code, tail = gate.clean_check()
        self.assertEqual(code, 1)
        self.assertIn("c.txt:1", tail)
        self.assertNotIn("Secretword".lower(), tail.lower())

    def test_clean_step_is_in_the_gate(self):
        self.assertIn("repository is clean", [s[0] for s in gate.steps(None)])

    def test_no_config_means_no_limiter_and_direct_run(self):
        os.environ["BM_CONFIG"] = os.path.join(self.tmp.name, "missing.toml")
        self.assertEqual(config.limiter(), ([], {}, 78))
        self.assertEqual(gate.sh("echo hi", heavy=True), (0, "hi"))
        self.assertEqual(gate.sh("exit 124", heavy=True)[0], 124)

    def test_limiter_config_is_read(self):
        cfg = os.path.join(self.tmp.name, "cfg.toml")
        with open(cfg, "w") as f:
            f.write('limiter = ["env", "X=1"]\nlimiter_busy_code = 7\n[limiter_env]\nLANE = "fast"\n')
        os.environ["BM_CONFIG"] = cfg
        self.assertEqual(config.limiter(), (["env", "X=1"], {"LANE": "fast"}, 7))
        self.assertEqual(gate.sh("echo $X $LANE", heavy=True), (0, "1 fast"))
        self.assertIn(7, gate.no_result_codes())


if __name__ == "__main__":
    unittest.main()
