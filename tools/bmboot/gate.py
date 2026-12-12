"""Gate of the unit path: the program decides by exit codes, not by an agent's words. Runs on the committed HEAD of
the current worktree; the result is stored under that commit. Outcomes: green, red, no_result (no slot, time out:
not counted as an attempt). Heavy steps go through the machine limiter if the local config names one
(see config.py); otherwise they run directly under `timeout`."""
import json
import os
import re
import subprocess
import time

from . import codemap, config, journal, plan, rerun, store

# Each worktree builds into its own target/ (cargo's default): a build folder shared between worktrees let a gate run
# a test binary built from another worktree, because cargo decides freshness by file times, not content.
ENV = {k: v for k, v in os.environ.items() if k != "CARGO_TARGET_DIR"} | {
    "PATH": os.path.expanduser("~/.cargo/bin") + os.pathsep + os.environ.get("PATH", "")}
TIMEOUT_CODE = 124         # `timeout`: time ran out

CYRILLIC = re.compile("[" + chr(0x400) + "-" + chr(0x4FF) + "]")
IPV4 = re.compile(r"(?<![\d.])(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})(?!\d)(?!\.\d)")
ALLOWED_IPS = {"127.0.0.1", "0.0.0.0"}
LOCALES = "locales/"


def sh(cmd, heavy=False, secs=600, tries=15, pause=20, full=None):  # the full run took 323 s under load, 360 was too close (2026-12-03)
    """Run a step. A heavy step with no free slot (the limiter's busy code) is tried again every `pause` seconds,
    `tries` times, so the gate itself waits a few minutes for room instead of giving no_result at once."""
    prefix, lim_env, busy = config.limiter() if heavy else ([], {}, None)
    argv = [*prefix, "timeout", str(secs), "bash", "-c", cmd] if heavy else ["bash", "-c", cmd]
    env = ENV | lim_env if heavy else ENV
    for _ in range(tries if prefix else 1):
        p = subprocess.run(argv, capture_output=True, text=True, env=env)
        if p.returncode != busy:
            break
        time.sleep(pause)
    out = (p.stdout + p.stderr).strip().splitlines()
    if full is not None:
        full[:] = out
    # The failing tests are named first: the last 25 lines alone often cut their names off (2026-12-01).
    failed = [l for l in out if re.match(r"^(---- .+ stdout ----|test .+ \.\.\. FAILED|thread .+ panicked at )", l)][:20]
    head = ["failing:", *failed, "last lines:"] if p.returncode and failed else []
    return p.returncode, "\n".join(head + out[-25:])


def no_result_codes():
    return {TIMEOUT_CODE, config.limiter()[2]}


def test_count(rev, files):
    n = 0
    for f in files:
        p = subprocess.run(["git", "show", f"{rev}:{f}"], capture_output=True, text=True)
        n += len(re.findall(r"#\[(tokio::)?test", p.stdout)) if p.returncode == 0 else 0
    return n


def clean_check():
    """Content of HEAD (files from `git ls-files`): no Cyrillic outside locales/, no IPv4 address except 127.0.0.1
    and 0.0.0.0, no word from `forbidden_words` of the local config. Returns (exit code, first hits with file:line)."""
    words = [w.lower() for w in config.forbidden_words()]
    names = subprocess.run(["git", "ls-files", "-z"], capture_output=True, text=True).stdout.split("\0")
    hits = []
    for f in filter(None, names):
        p = subprocess.run(["git", "show", f"HEAD:{f}"], capture_output=True)
        if p.returncode or b"\0" in p.stdout:
            continue
        for n, line in enumerate(p.stdout.decode("utf-8", "replace").splitlines(), 1):
            if CYRILLIC.search(line) and not f.startswith(LOCALES):
                hits.append(f"{f}:{n}: Cyrillic outside locales/")
            for m in IPV4.finditer(line):
                if all(int(g) <= 255 for g in m.groups()) and m.group(0) not in ALLOWED_IPS:
                    hits.append(f"{f}:{n}: IPv4 address")
            low = line.lower()
            for w in words:
                if w in low:
                    hits.append(f"{f}:{n}: forbidden word from the local config")
    return (1, "\n".join(hits[:10])) if hits else (0, "")


def code_lines_added(base):
    """Added .rs lines that are code or tests: blank lines and comment lines (//, ///, //!) are not counted, so the size
    limit does not punish documentation (center decision 2026-11-30, after three first units of wave 2 went over)."""
    diff = subprocess.run(["git", "diff", "-U0", base, "HEAD", "--", "*.rs"], capture_output=True, text=True).stdout
    n = 0
    for line in diff.splitlines():
        if line.startswith("+") and not line.startswith("+++"):
            t = line[1:].strip()
            if t and not t.startswith("//"):
                n += 1
    return n


def size_limit_of(unit, u):
    """The unit's size limit (R-035): the setting, or a legacy limit of an already merged unit. After a failed review of
    this unit (a "review" journal event with verdict fail) the fix round may exceed it by the review-fix tolerance
    (a setting, R-106), only with the fix and its tests."""
    limit = u.get("size_limit") or plan.settings().get("unit_size_limit", 100)
    if any(e.get("verdict") == "fail" for e in journal.read("review", unit)):
        limit += plan.settings().get("review_fix_tolerance", 20)
    return limit


def format_skips_added(base):
    """Added .rs lines that turn formatting off. The size limit is counted on formatted code, so a unit may not pack
    lines under a formatting skip (found by the U-145 review: a test was packed from 22 lines into 5 to fit)."""
    diff = subprocess.run(["git", "diff", "-U0", base, "HEAD", "--", "*.rs"], capture_output=True, text=True).stdout
    return sum(1 for line in diff.splitlines()
               if line.startswith("+") and not line.startswith("+++") and "rustfmt::skip" in line)


def read_text(path):
    with open(path, encoding="utf-8", errors="replace") as fh:
        return fh.read()


def modules_check():
    """Every .rs file under crates/*/src is part of the build: a file other than lib.rs, main.rs and mod.rs is declared
    by `mod <name>;` in a sibling file (or in the parent's mod.rs for a directory), so no code escapes compile, lint
    and tests (found by the U-116 review: an undeclared tasks.rs passed a green gate). Files under src/bin/ are their
    own crates and are skipped. Returns (exit code, the undeclared files)."""
    names = subprocess.run(["git", "ls-files", "-z", "crates"], capture_output=True, text=True).stdout.split("\0")
    rs = [f for f in names if re.fullmatch(r"crates/[^/]+/src/.+\.rs", f) and "/src/bin/" not in f]
    missing = []
    for f in rs:
        d, name = os.path.split(f)
        stem = name[:-3]
        if stem in ("lib", "main", "mod"):
            continue
        # A module file is declared in a file of its own directory (lib.rs, main.rs, mod.rs or a sibling) or in the
        # parent module file `<dir>.rs`.
        owners = [s for s in rs if os.path.dirname(s) == d and s != f] + [s for s in rs if s == d + ".rs"]
        decl = re.compile(r"^\s*(pub(\([^)]*\))?\s+)?mod\s+" + re.escape(stem) + r"\s*;", re.M)
        if not any(decl.search(read_text(o)) for o in owners):
            missing.append(f)
    return (1 if missing else 0), "\n".join(f"{m}: not declared by any mod, so it is not built" for m in missing)


def covered_by_workspace_tests(check):
    """True for `cargo test -p <crate>...` (at most one plain test-name filter, no other options), or several joined by &&."""
    one = r"cargo test(?: -p [A-Za-z0-9_-]+)+(?: [A-Za-z0-9_:]+)?"
    return re.fullmatch(rf"{one}(?: && {one})*", check.strip()) is not None


def steps(unit_check):
    s = []
    if os.path.exists("Cargo.toml"):
        s += [("format", "cargo fmt --all -- --check", False),
              # Cargo.lock must match the manifests: a unit that adds a dependency without its lock line left main's
              # lock to be rewritten by the next build in the main folder, which blocked every merge (2026-12-02)
              ("lock file", "cargo metadata --locked --offline --format-version 1", False),
              ("lint and types", "cargo clippy --workspace --all-targets -- -D warnings", True),
              ("tests", "cargo test --workspace", True)]
    if unit_check and covered_by_workspace_tests(unit_check) and os.path.exists("Cargo.toml"):
        # `cargo test -p <crate> [filter]` is a subset of the workspace tests that just ran: running it again cost
        # about 18 s on every unit gate and every merge (2026-12-01).
        s.append(("unit check", lambda: (0, "covered by the workspace tests"), False))
    elif unit_check:
        s.append(("unit check", unit_check, "cargo" in unit_check))
    s.append(("every file is built", modules_check, False))
    s.append(("code map", lambda: codemap.run(check=True), False))
    s.append(("repository is clean", clean_check, False))
    return s


WINDOWS = "x86_64-pc-windows-msvc"


def windows_lint(changed):
    """Lint for Windows, on this machine, of the crates whose changed files hold code that differs between systems:
    such code reached main unseen and kept it red on Windows for hours (2026-12-03). It only checks, it does not link."""
    crates = []
    for f in changed:
        if os.path.exists(f) and re.search(r"#\[(cfg|cfg_attr)\([^\n]*(unix|windows|target_os)", read_text(f)):
            m = re.match(r"crates/([^/]+)/", f)
            if m and m.group(1) not in crates:
                crates.append(m.group(1))
    if not crates:
        return None
    return f"cargo clippy {' '.join('-p ' + c for c in crates)} --all-targets --target {WINDOWS} -- -D warnings"


def affected_tests(changed, unit_check):
    """The tests a unit can have changed: its crates and every crate that depends on them, as one `cargo test -p` command;
    None means the whole workspace. The merge runs the whole workspace before main moves, so nothing reaches main with
    fewer tests. 164 of 188 units touched at most 3 of 23 crates; the whole run took 303 s of a gate (2026-12-04)."""
    dirs = set()
    for f in changed:
        m = re.match(r"crates/([^/]+)/", f)
        if not m and f != "docs/code-map.md":  # a manifest, a template, the lock file: anything may depend on it
            return None
        if m:
            dirs.add(m.group(1))
    meta = subprocess.run(["cargo", "metadata", "--no-deps", "--offline", "--format-version", "1"], capture_output=True,
                          text=True, env=ENV)
    if meta.returncode or not dirs:
        return None
    packages = json.loads(meta.stdout)["packages"]
    chosen = {p["name"] for p in packages if os.path.basename(os.path.dirname(p["manifest_path"])) in dirs}
    if len(chosen) != len(dirs):
        return None
    while more := {p["name"] for p in packages if chosen & {d["name"] for d in p["dependencies"]}} - chosen:
        chosen |= more
    if unit_check and covered_by_workspace_tests(unit_check):  # the unit's own check counts as run by this step
        chosen |= set(re.findall(r" -p ([A-Za-z0-9_-]+)", unit_check))
    return "cargo test" + "".join(f" -p {c}" for c in sorted(chosen))


def run_failed_again(step, lines, tries):
    """Run the failed tests of the red step "tests" once more; the step turns green if every one of them passes."""
    names = rerun.failed_tests(step["code"], lines)
    if not names:
        return
    again = []
    code, tail = sh(rerun.command(names), True, tries=tries, full=again)
    if code == 0 and rerun.all_passed(names, again):
        step.update(code=0, outcome="green", flaky=names,
                    tail=f"{step['tail']}\nfailed once and passed on a second run: {' '.join(names)}")
    elif code in no_result_codes():
        step.update(code=code, outcome="no_result", tail=tail)
    else:
        step.update(tail=f"{step['tail']}\nsecond run:\n{tail}")


def run(unit, who="program", allow_test_removal=False, tries=15, check=None, size=True, rerun_failed=False):
    """`check` replaces the unit's own check (a merge batch joins the checks of its units); size=False skips the unit
    size steps (a merge batch adds several units at once, each already passed its own size check). rerun_failed=True (the
    merge) runs every test program and, when the step "tests" alone is red, runs its failed tests once more."""
    commit = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
    res = []
    if subprocess.run(["git", "status", "--porcelain"], capture_output=True, text=True).stdout.strip():
        res.append({"name": "all committed", "code": 1, "outcome": "red", "tail": "there are uncommitted changes"})
    u = plan.unit(unit)
    todo = steps(u.get("check") if check is None else check)
    if check is None and os.path.exists("Cargo.toml"):  # the unit's own gate; merges do not repeat it
        base = subprocess.run(["git", "merge-base", "HEAD", "main"], capture_output=True, text=True).stdout.strip()
        files = subprocess.run(["git", "diff", "--name-only", base, "HEAD", "--", "*.rs"], capture_output=True, text=True)
        every = subprocess.run(["git", "diff", "--name-only", base, "HEAD"], capture_output=True, text=True).stdout.split()
        narrow = affected_tests(every, u.get("check"))
        todo = [(n, narrow if n == "tests" and narrow else c, h) for n, c, h in todo]
        lint = windows_lint(files.stdout.split())
        if lint:
            todo.insert(3, ("lint for Windows", lint, True))
    test_lines = []
    for name, cmd, heavy in todo:
        if rerun_failed and name == "tests":
            code, tail = sh(f"{cmd} --no-fail-fast", heavy, tries=tries, full=test_lines)
        else:
            code, tail = cmd() if callable(cmd) else sh(cmd, heavy, tries=tries)
        out = "green" if code == 0 else "no_result" if heavy and code in no_result_codes() else "red"
        res.append({"name": name, "code": code, "outcome": out, "tail": tail})
    base = subprocess.run(["git", "merge-base", "HEAD", "main"], capture_output=True, text=True).stdout.strip()
    changed = subprocess.run(["git", "diff", "--name-only", base, "HEAD", "--", "*.rs"], capture_output=True,
                             text=True).stdout.split()
    added = code_lines_added(base) if base and size else 0
    limit = size_limit_of(unit, u)
    if added > limit:
        res.append({"name": "unit size", "code": 1, "outcome": "red",
                    "tail": f"{added} .rs lines added, limit {limit} (R-035): the center splits the unit"})
    skips = format_skips_added(base) if base and size else 0
    if skips:
        res.append({"name": "unit size", "code": 1, "outcome": "red",
                    "tail": f"{skips} formatting skip(s) added (rustfmt::skip): the size is counted on formatted code"})
    if base and test_count(base, changed) > test_count("HEAD", changed) and not allow_test_removal:
        res.append({"name": "tests not removed", "code": 1, "outcome": "red",
                    "tail": "fewer tests than before: only through review and the center's word (--allow-test-removal)"})
    not_green = [r for r in res if r["outcome"] != "green"]
    if rerun_failed and [(r["name"], r["outcome"]) for r in not_green] == [("tests", "red")]:
        run_failed_again(not_green[0], test_lines, tries)
    # One commit, one outcome: a red and a green on the same commit mean a flaky check (same input, different
    # result). It stays red for this commit; the fix is a new commit.
    # Same input = same commit and the same gate (tree of tools/ in main): results of an older gate are not compared.
    gv = subprocess.run(["git", "-C", journal.repo_root(), "rev-parse", "HEAD:tools"], capture_output=True,
                        text=True).stdout.strip()
    old = store.read("gates", commit)
    seen = {o["outcome"] for o in ([old] + old.get("earlier", []) if old else []) if o.get("gate") == gv} - {"no_result"}
    now = "red" if any(r["outcome"] == "red" for r in res) else None if any(
        r["outcome"] == "no_result" for r in res) else "green"
    if now and seen and seen != {now}:
        res.append({"name": "one commit one outcome", "code": 1, "outcome": "red",
                    "tail": "the gate already gave another outcome on this commit: the check is flaky; fix with a new commit"})
    outs = {r["outcome"] for r in res}
    outcome = "red" if "red" in outs else "no_result" if "no_result" in outs else "green"
    store.write("gates", commit, {"unit": unit, "outcome": outcome, "gate": gv, "steps": res})
    journal.append("gate", unit=unit, commit=commit, outcome=outcome, who=who,
                   failed=[r["name"] for r in res if r["outcome"] != "green"] or None)
    return outcome, res
