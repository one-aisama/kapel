#!/usr/bin/env python3
"""Form check of docs/requirements.md.

Every requirement is a block that starts with "### R-NNN <short name>" and has the lines "- What:", "- Check:",
"- Source:", "- Origin:". Checks: unique growing ids, all four lines present and non-empty, origin from the closed
list (optionally followed by a parenthetical), no vague words, "What" says what, not how (no code names).
Exit code 0: form is fine; 1: findings printed. Run: python3 tools/req_check.py [path]
"""
import re
import sys

PATH = sys.argv[1] if len(sys.argv) > 1 else "docs/requirements.md"
FIELDS = ("What", "Check", "Source", "Origin")
ORIGINS = ("owner's view", "owner's decision", "derived")
VAGUE = ("clarify later", "tbd", "todo", "etc.", "etc", "and so on", "and so forth", "where possible",
         "if needed", "as needed", "if necessary", "as necessary", "somewhere", "within reason",
         "depending on the situation", "appropriate", "quickly", "conveniently", "easily", "sufficient",
         "optimal", "as much as possible", "some of")
HOW = re.compile(r"`[^`]*\b(fn|struct|impl|crate|tokio|serde|cargo|ratatui)\b[^`]*`")

text = open(PATH, encoding="utf-8").read()
blocks = re.split(r"^### ", text, flags=re.M)[1:]
findings, last = [], 0
for b in blocks:
    head = b.split("\n", 1)[0].strip()
    m = re.match(r"R-(\d{3}) \S", head)
    if not m:
        findings.append(f"heading is not \"R-NNN name\": \"{head[:60]}\"")
        continue
    n = int(m.group(1))
    if n <= last:
        findings.append(f"R-{n:03d}: number does not grow (after R-{last:03d})")
    last = n
    vals = {}
    for f in FIELDS:
        fm = re.search(rf"^- {f}:\s*(.+)$", b, flags=re.M)
        if not fm or not fm.group(1).strip():
            findings.append(f"R-{n:03d}: no '{f}:' line or it is empty")
        else:
            vals[f] = fm.group(1).strip()
    o = vals.get("Origin", "")
    if o and not o.startswith(ORIGINS):
        findings.append(f"R-{n:03d}: origin is not from the list {ORIGINS}: '{o[:40]}'")
    low = b.lower()
    for w in VAGUE:
        if re.search(rf"(?<!\w){re.escape(w)}(?!\w)", low):
            findings.append(f"R-{n:03d}: vague word '{w}'")
    if HOW.search(vals.get("What", "")):
        findings.append(f"R-{n:03d}: 'What' says how (name of code or library)")
print(f"requirements {len(blocks)}, findings {len(findings)}")
for f in findings:
    print("-", f)
sys.exit(1 if findings or not blocks else 0)
