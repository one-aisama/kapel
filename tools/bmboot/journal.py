"""Bootstrap event journal: the role of the Kapel journal until BM exists. Append-only JSONL with fsync,
time set by the program, never by an agent. Lives in <main repo>/.bm/, shared by all worktrees of the repository."""
import json
import os
import subprocess
import time
import uuid


_roots = {}


def repo_root():
    cwd = os.getcwd()
    if cwd not in _roots:
        common = subprocess.run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
                                capture_output=True, text=True, check=True).stdout.strip()
        _roots[cwd] = os.path.dirname(common)
    return _roots[cwd]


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


# Parsed once per process and reused while the file is unchanged (size and mtime): reading the whole journal per
# unit made `bm status` take about a minute at 5500 events and held the main lock (2026-12-01).
_cache = {"key": None, "evs": [], "status": {}}


def _events():
    p = os.path.join(state_dir(), "journal.jsonl")
    if not os.path.exists(p):
        return [], {}
    st = os.stat(p)
    key = (p, st.st_size, st.st_mtime_ns)
    if _cache["key"] != key:
        with open(p, encoding="utf-8") as f:
            evs = [json.loads(line) for line in f if line.strip()]
        status = {}
        for e in evs:
            if e["kind"] == "status" and e.get("unit") is not None:
                status[e["unit"]] = e["status"]
        _cache.update(key=key, evs=evs, status=status)
    return _cache["evs"], _cache["status"]


def read(kind=None, unit=None):
    evs, _ = _events()
    return [e for e in evs if (kind is None or e["kind"] == kind) and (unit is None or e.get("unit") == unit)]


def unit_status(unit):
    """Last status the program set for the unit (closed list, machine names), or "in_list"."""
    return _events()[1].get(unit, "in_list")


def statuses():
    """Last status of every unit that has one, in the order the units first got a status."""
    return dict(_events()[1])
