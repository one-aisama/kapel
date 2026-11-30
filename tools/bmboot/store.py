"""Gate results and reviewer verdicts, each keyed by the commit they were made on (the commit is the fingerprint): a result for
another commit does not count. Written only by the program (gate, verdict), never by an agent."""
import json
import os

from . import journal


def _path(kind, commit):
    return os.path.join(journal.state_dir(kind), f"{commit}.json")


def write(kind, commit, record):
    """A new result for the same commit does not erase the old one: earlier results stay in "earlier"."""
    old = read(kind, commit)
    earlier = (old.pop("earlier", []) + [old]) if old else []
    with open(_path(kind, commit), "w", encoding="utf-8") as f:
        json.dump({"commit": commit, **record, "earlier": earlier}, f, ensure_ascii=False, indent=1)


def read(kind, commit):
    p = _path(kind, commit)
    if not os.path.exists(p):
        return None
    with open(p, encoding="utf-8") as f:
        return json.load(f)
