"""Code map built from module headers: a script builds it, nobody edits it by hand. Every Rust source file starts with
"//! <purpose>". --check fails on a file without a header or on a stale map, so a stale map never reaches main."""
import glob
import os

from . import journal

MAP = os.path.join("docs", "code-map.md")


def build():
    rows, missing = [], []
    for f in sorted(glob.glob("crates/*/src/**/*.rs", recursive=True)):
        with open(f, encoding="utf-8") as fh:
            first = fh.readline().strip()
        if first.startswith("//!") and first[3:].strip():
            rows.append(f"| `{f}` | {first[3:].strip()} |")
        else:
            missing.append(f)
    text = ("# Code map — built by `tools/bm codemap` from module headers; do not edit by hand\n\n"
            "| File | Purpose |\n|---|---|\n" + "\n".join(rows) + "\n")
    return text, missing


def run(check=False):
    text, missing = build()
    if missing:
        return 1, 'no header "//! purpose": ' + ", ".join(missing)
    if check:
        cur = ""
        if os.path.exists(MAP):
            with open(MAP, encoding="utf-8") as fh:
                cur = fh.read()
        return (0, "code map is fresh") if cur == text else (1, "code map is stale: run tools/bm codemap")
    os.makedirs(os.path.dirname(MAP), exist_ok=True)
    with open(MAP, "w", encoding="utf-8") as fh:
        fh.write(text)
    journal.append("codemap", files=text.count("\n| `"))
    return 0, f"code map: {text.count(chr(10) + '| `')} files"
