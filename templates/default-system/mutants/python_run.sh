# Judges the one mutant named by KAPEL_MUTANT_PATH, KAPEL_MUTANT_LINE and KAPEL_MUTANT_CHANGE (from -> to, first occurrence on the line).
# Runs the tests with python -m pytest -x -q (stop at the first failure, quiet) and restores the file whatever the result.
# Exits non-zero when the tests failed (killed) and 0 when they passed (survived).
# Needs pytest; when it is missing the script notes it, reports the tool and exits 69.
if ! python -m pytest --version >/dev/null 2>&1; then
  echo "note: pytest is missing, the mutant was not judged"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: pytest" >>"$KAPEL_TOOL_REPORT"
  # 69 is the missing-tool exit code.
  exit 69
fi
tmp=$(mktemp -d)
cp -p "$KAPEL_MUTANT_PATH" "$tmp/orig"
trap 'cp -p "$tmp/orig" "$KAPEL_MUTANT_PATH"; rm -rf "$tmp"' EXIT
from=${KAPEL_MUTANT_CHANGE%% -> *}
to=${KAPEL_MUTANT_CHANGE#* -> }
# The spot is found as python_candidates.sh finds it: strings and comments are blanked with spaces of the same length,
# words match on word boundaries, and < > + - skip the compound operators; the swap is then made at that position of the original line.
# When nothing was replaced the script exits 2 without a verdict.
awk -v n="$KAPEL_MUTANT_LINE" -v from="$from" -v to="$to" '
  function blank(s, re,   out) {
    out = ""
    while (match(s, re)) { out = out substr(s, 1, RSTART - 1) sprintf("%" RLENGTH "s", ""); s = substr(s, RSTART + RLENGTH) }
    return out s
  }
  function find(s, w,   at, off, pos) {
    off = 0
    while ((at = index(s, w)) > 0) {
      pos = off + at
      if (w !~ /^[A-Za-z]/ || (substr(s, at - 1, 1) !~ /[A-Za-z0-9_]/ && substr(s, at + length(w), 1) !~ /[A-Za-z0-9_]/)) return pos
      off = pos
      s = substr(s, at + 1)
    }
    return 0
  }
  NR == n && !done {
    line = blank($0, "\"[^\"]*\"")
    line = blank(line, "\047[^\047]*\047")
    line = blank(line, "#.*")
    if (from ~ /^[<>+-]$/) line = blank(line, "==|!=|<=|>=|<<|>>|->|\\+=|-=|\\*\\*")
    if (i = find(line, from)) { $0 = substr($0, 1, i - 1) to substr($0, i + length(from)); done = 1 }
  }
  { print }
  END { exit !done }' "$tmp/orig" >"$KAPEL_MUTANT_PATH" || exit 2
# Without this a cached .pyc of an earlier mutant of the same size and second would be loaded.
export PYTHONDONTWRITEBYTECODE=1
python -m pytest -x -q >&2
# A failing run (any non-zero code) means the tests caught the mutant; only a pass is a survivor.
[ $? -eq 0 ] && exit 0
exit 1
