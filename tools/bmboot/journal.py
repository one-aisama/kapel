"""Bootstrap event journal: the role of the Build Manager journal until BM exists. Append-only JSONL with fsync,
time set by the program, never by an agent. Lives in <main repo>/.bm/, shared by all worktrees of the repository."""
import json
import os
import subprocess
import time
import uuid


def repo_root():
    common = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
                            capture_output=True, text=True, check=True).stdout.strip()
    return os.path.dirname(common)


def state_dir(*sub):
    d = os.path.join(os.environ.get("BM_STATE") or os.path.join(repo_root(), ".bm"), *sub)
    os.makedirs(d, exist_ok=True)
    return d


def append(kind, **fields):
    """Write one event and return it. Fields with None are dropped."""
    ev = {"id": uuid.uuid4().hex[:12], "ts": time.strftime("%Y-%m-%dT%H:%M:%S%z"), "kind": kind}
    ev.update({k: v for k, v in fields.items() if v is not None})
    with open(os.path.join(state_dir(), "journal.jsonl"), "a", encoding="utf-8") as f:
        f.write(json.dumps(ev, ensure_ascii=False) + "\n")
        f.flush()
        os.fsync(f.fileno())
    return ev


def read(kind=None, unit=None):
    p = os.path.join(state_dir(), "journal.jsonl")
    if not os.path.exists(p):
        return []
    with open(p, encoding="utf-8") as f:
        evs = [json.loads(line) for line in f if line.strip()]
    return [e for e in evs if (kind is None or e["kind"] == kind) and (unit is None or e.get("unit") == unit)]


def unit_status(unit):
    """Last status the program set for the unit (closed list, machine names), or "in_list"."""
    st = [e["status"] for e in read("status", unit)]
    return st[-1] if st else "in_list"
