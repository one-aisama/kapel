"""Merge into main: the role of the BM merge queue until BM exists. Only a unit whose branch head has a green gate and
a passing verdict on that same commit gets in. The merge and the full gate run in a separate merge worktree; main moves
only by a fast-forward to a merged commit whose full gate is green (done = merged and the full run is green). An
interrupted merge leaves main untouched.
Flaky tests: a full run that is red in its tests alone runs the failed ones once more on the same tip; if all pass it
counts as green and the journal gets a "flaky_test" event with their names.
Batch: `run(X)` also takes up to merge_batch_size - 1 other running, approved units (setting, default 6), merges them
one after another after X (a unit that conflicts is left out) and runs one full gate on the batch tip. A red batch
leaves main untouched and X is merged again alone, so X gets its own outcome as before; the others stay running."""
import os
import re
import subprocess

from . import codemap, gate, journal, plan, store

BATCH_SIZE = 6  # 4 while the queue was about 15 units long (2026-12-03)


def git(*a, check=True, cwd=None):
    return subprocess.run(["git", *a], capture_output=True, text=True, check=check, cwd=cwd).stdout.strip()


def head_of(unit):
    return git("rev-parse", "--verify", "-q", f"unit/{unit}", check=False)


def not_approved(head):
    """Why the commit may not be merged, or None."""
    g, v = store.read("gates", head), store.read("verdicts", head)
    if not g or g["outcome"] != "green":
        return f"no green gate on {head[:10]}"
    if not v or v["verdict"] != "pass":
        return f"no reviewer approval on {head[:10]}"
    return None


def suspects():
    """Heads that ride in no batch any more: 2 points. The only other unit of a red batch, or a unit red alone, gets 2
    at once; one of several gets 1, so a second red batch puts it out and the innocent ones keep riding (5 units of one
    red batch had to land one by one, 2026-12-03). Such a unit still lands by its own merge; a new commit clears it."""
    points = {}
    for e in journal.read("merge_suspect"):
        for h in e["heads"]:
            points[h] = points.get(h, 0) + e.get("points", 2 if len(e["heads"]) == 1 else 1)
    return {h for h, n in points.items() if n >= 2}


def candidates(unit, n):
    """Up to n other running units whose branch head is approved and not yet in main."""
    out, suspect = [], suspects()
    for u, st in journal.statuses().items():
        if len(out) >= n:
            break
        if u == unit or st != "running":
            continue
        head = head_of(u)
        if head and head not in suspect and not not_approved(head) and subprocess.run(
                ["git", "merge-base", "--is-ancestor", head, "main"], capture_output=True).returncode:
            out.append(u)
    return out


def run(unit, tries=18, batch_size=None):
    if journal.unit_status(unit) == "done":
        return "green", "already done"
    head = head_of(unit)
    if not head:
        return "refused", f"no branch unit/{unit}"
    why = not_approved(head)
    if why:
        return "refused", why
    root = journal.repo_root()
    if git("rev-parse", "--abbrev-ref", "HEAD", cwd=root) != "main" or git("status", "--porcelain", cwd=root):
        return "refused", "the main folder is not on main or has uncommitted changes"
    n = int(batch_size or plan.settings().get("merge_batch_size", BATCH_SIZE))
    # More than fit: units that conflict with main do not take the places of those that merge (batches of 2-3 units
    # while 10 waited, 2026-12-04). attempt() leaves in `extra` only the units that are in the batch.
    extra = candidates(unit, 4 * n) if n > 1 else []
    outcome, why = attempt(unit, extra, root, tries, n)
    if outcome == "batch_red":
        heads = [head_of(u) for u in extra]
        outcome, why = attempt(unit, [], root, tries)
        if outcome == "green":  # green alone: the others broke the batch
            journal.append("merge_suspect", unit=unit, heads=heads, points=2 if len(heads) == 1 else 1)
        if outcome == "red":  # red alone explains the batch: nothing is known against the others
            journal.append("merge_suspect", unit=unit, heads=[head], points=2)
    return outcome, why


def attempt(unit, extra, root, tries, size=1):
    """Merge `unit` and then `extra` in a merge worktree, run the full gate on the tip, fast-forward main if green.
    Returns "batch_red" when a batch of more than one unit is red (main untouched)."""
    old = git("rev-parse", "main")
    tmp = os.path.join(journal.state_dir("wt"), f"merge-{unit}")
    git("worktree", "remove", "--force", tmp, check=False)
    git("worktree", "add", "--detach", "-q", tmp, old)
    here = os.getcwd()
    merged = {}
    try:
        os.chdir(tmp)
        for u in [unit, *extra]:
            if len(merged) >= size:
                break
            if merge_one(u):
                merged[u] = git("rev-parse", "HEAD")
            elif u == unit:
                os.chdir(here)
                git("worktree", "remove", "--force", tmp, check=False)
                journal.append("merge", unit=unit, outcome="red", cause="conflict with main", commit=head_of(unit))
                return "red", "conflict with main: for the center"
        extra[:] = [u for u in merged if u != unit]
        tip = git("rev-parse", "HEAD")
        checks = " && ".join(dict.fromkeys(c for c in (plan.unit(u).get("check") for u in merged) if c and not repeated(c)))
        outcome, steps = gate.run(unit, who="program", tries=tries, check=checks, size=len(merged) == 1,
                                  rerun_failed=True)
    finally:
        os.chdir(here)
    flaky = [t for s in steps for t in s.get("flaky", [])]
    if flaky and outcome == "green":
        journal.append("flaky_test", unit=unit, units=list(merged), commit=tip, tests=flaky)
    if outcome != "green":
        git("worktree", "remove", "--force", tmp, check=False)
        if len(merged) > 1:
            journal.append("merge_batch", unit=unit, units=list(merged), outcome=outcome, commit=tip)
            return ("batch_red", "") if outcome == "red" else (outcome, "main untouched; repeat")
        journal.append("merge", unit=unit, outcome=outcome, commit=tip, cause="full run after the merge")
        return outcome, "main untouched; the unit goes to the center" if outcome == "red" else "main untouched; repeat"
    if git("rev-parse", "main") != old:
        git("worktree", "remove", "--force", tmp, check=False)
        return "no_result", "main moved during the check: repeat"
    git("merge", "--ff-only", "-q", tip, cwd=root)
    git("worktree", "remove", "--force", tmp, check=False)
    if len(merged) > 1:
        journal.append("merge_batch", unit=unit, units=list(merged), outcome="green", commit=tip)
    for u, c in merged.items():
        journal.append("merge", unit=u, outcome="green", commit=c)
        journal.append("status", unit=u, status="done", commit=c, who="program")
    also = f" (batch with {' '.join(u for u in merged if u != unit)})" if len(merged) > 1 else ""
    note = f" flaky: {' '.join(flaky)}" if flaky else ""
    return "green", f"done: {tip[:10]}{also}{note}"


def repeated(check):
    """True for a unit check that the full run of the merge runs anyway: `cargo test -p <crate>` with a name filter, one
    test file (--test) or the library tests (--lib). The unit's own gate ran it on the branch head, so a missing test
    file is found there. One such check in a batch repeated the tests of all its units (212 s of a 7-minute merge)."""
    return gate.covered_by_workspace_tests(re.sub(r" --(?:lib|test [A-Za-z0-9_-]+)(?= |$)", "", check))


def merge_one(unit):
    """Merge the unit's branch into the current worktree as its own commit. False (and nothing merged) on a conflict
    that is not only in generated files."""
    # rerere off: a remembered resolution would hide the conflict from the generated-file check below
    if subprocess.run(["git", "-c", "rerere.enabled=false", "merge", "--no-ff", "-m", f"Merge {unit}", f"unit/{unit}"],
                      capture_output=True).returncode and not regenerate_conflicts():
        git("merge", "--abort", check=False)
        return False
    # Two units that add `mod` lines to one lib.rs merge without a conflict but out of rustfmt's order: a good unit was
    # red on the format step alone (7 times in a day, 2026-12-03). The merge commit itself carries the formatted text.
    if os.path.exists("Cargo.toml") and git("rev-parse", "-q", "--verify", "HEAD^2", check=False):
        subprocess.run(["cargo", "fmt", "--all"], capture_output=True, env=gate.ENV)
        if git("status", "--porcelain", "--untracked-files=no"):
            git("commit", "-q", "-a", "--amend", "--no-edit", "--no-verify")
    return True


def _regen_lock():
    subprocess.run(["cargo", "metadata", "--format-version", "1"], capture_output=True, env=gate.ENV, check=True)


GENERATED = {"Cargo.lock": _regen_lock, "docs/code-map.md": lambda: codemap.run()}


def regenerate_conflicts():
    """A conflict only in generated files (the lock file, the code map) is solved by taking main's copy and building
    the file again; any other conflict goes back to the center."""
    files = git("diff", "--name-only", "--diff-filter=U", check=False).split()
    if not files or not set(files) <= set(GENERATED):
        return False
    for f in files:
        git("checkout", "--ours", "--", f)
        GENERATED[f]()
        git("add", f)
    return subprocess.run(["git", "commit", "--no-edit", "-q"], capture_output=True).returncode == 0
