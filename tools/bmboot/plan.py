"""Plan of the Build Manager build (role of the BM plan file until BM exists): plan/plan.toml, written only by the
center. Items have a parent requirement; units have dependencies, files, size and their own check.
Statuses are not in the file: the program keeps them in the journal."""
import os
import tomllib

from . import journal


def load():
    p = os.path.join(journal.repo_root(), "plan", "plan.toml")
    if not os.path.exists(p):
        return {"item": [], "unit": []}
    with open(p, "rb") as f:
        return tomllib.load(f)


def unit(uid):
    for u in load().get("unit", []):
        if u["id"] == uid:
            return u
    return {"id": uid}


def ready():
    """Units whose dependencies are all done and which are not started yet (status in_list)."""
    units = load().get("unit", [])
    done = {u["id"] for u in units if journal.unit_status(u["id"]) == "done"}
    return [u["id"] for u in units if journal.unit_status(u["id"]) == "in_list" and set(u.get("deps", [])) <= done]


def settings():
    """Number-settings of the build (R-106); their history is the git history of plan/plan.toml."""
    return load().get("settings", {})


def give_out_check(uid, limit=None):
    """Check before giving a unit out (R-035, R-037): size within the limit, own check, list of files, a link to an
    existing plan item that has a parent requirement. Own base = all dependencies done, base is main."""
    p = load()
    limit = limit or settings().get("unit_size_limit", 100)
    u = unit(uid)
    items = {i["id"]: i for i in p.get("item", [])}
    bad = []
    if int(u.get("size", 10**6)) > limit:
        bad.append(f"size estimate {u.get('size')} is over the limit {limit}")
    if not u.get("check"):
        bad.append("no way to check")
    if not u.get("files"):
        bad.append("no list of files")
    if u.get("item") not in items or not items[u["item"]].get("parent"):
        bad.append("no link to a requirement")
    return bad
