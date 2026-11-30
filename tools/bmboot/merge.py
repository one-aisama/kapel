"""Merge of one unit into main: the role of the BM merge queue until BM exists (queue of one). Only a unit whose
branch head has a green gate and a passing verdict on that same commit gets in. The merge and the full gate run in a
separate merge worktree; main moves only by a fast-forward to a merged commit whose full gate is green
(done = merged and the full run is green). An interrupted merge leaves main untouched."""
import os
import subprocess

from . import codemap, gate, journal, store


def git(*a, check=True, cwd=None):
    return subprocess.run(["git", *a], capture_output=True, text=True, check=check, cwd=cwd).stdout.strip()


def run(unit, tries=18):
    branch = f"unit/{unit}"
    head = git("rev-parse", branch)
    g, v = store.read("gates", head), store.read("verdicts", head)
    if not g or g["outcome"] != "green":
        return "refused", f"no green gate on {head[:10]}"
    if not v or v["verdict"] != "pass":
        return "refused", f"no reviewer approval on {head[:10]}"
    root = journal.repo_root()
    if git("rev-parse", "--abbrev-ref", "HEAD", cwd=root) != "main" or git("status", "--porcelain", cwd=root):
        return "refused", "the main folder is not on main or has uncommitted changes"
    old = git("rev-parse", "main")
    tmp = os.path.join(journal.state_dir("wt"), f"merge-{unit}")
    git("worktree", "remove", "--force", tmp, check=False)
    git("worktree", "add", "--detach", "-q", tmp, old)
    here = os.getcwd()
    try:
        os.chdir(tmp)
        # rerere off: a remembered resolution would hide the conflict from the generated-file check below
        if subprocess.run(["git", "-c", "rerere.enabled=false", "merge", "--no-ff", "-m", f"Merge {unit}", branch],
                          capture_output=True).returncode:
            if not regenerate_conflicts():
                git("merge", "--abort", check=False)
                journal.append("merge", unit=unit, outcome="red", cause="conflict with main", commit=head)
                return "red", "conflict with main: for the center"
        merged = git("rev-parse", "HEAD")
        outcome, _ = gate.run(unit, who="program", tries=tries)
    finally:
        os.chdir(here)
    if outcome != "green":
        git("worktree", "remove", "--force", tmp, check=False)
        journal.append("merge", unit=unit, outcome=outcome, commit=merged, cause="full run after the merge")
        return outcome, "main untouched; the unit goes to the center" if outcome == "red" else "main untouched; repeat"
    if git("rev-parse", "main") != old:
        git("worktree", "remove", "--force", tmp, check=False)
        return "no_result", "main moved during the check: repeat"
    git("merge", "--ff-only", "-q", merged, cwd=root)
    git("worktree", "remove", "--force", tmp, check=False)
    journal.append("merge", unit=unit, outcome="green", commit=merged)
    journal.append("status", unit=unit, status="done", commit=merged, who="program")
    return "green", f"done: {merged[:10]}"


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
