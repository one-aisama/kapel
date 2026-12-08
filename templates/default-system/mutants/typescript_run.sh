# Judges the one mutant named by KAPEL_MUTANT_PATH, KAPEL_MUTANT_LINE and KAPEL_MUTANT_CHANGE (from -> to, first occurrence on the line).
# Runs the project's test script with npm test and restores the file whatever the result.
# Exits non-zero when the tests failed (killed) and 0 when they passed (survived).
# Needs npm; when it is missing the script notes it, reports the tool and exits 69.
if ! npm --version >/dev/null 2>&1; then
  echo "note: npm is missing, the mutant was not judged"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: npm" >>"$KAPEL_TOOL_REPORT"
  # 69 is the missing-tool exit code.
  exit 69
fi
tmp=$(mktemp -d)
cp -p "$KAPEL_MUTANT_PATH" "$tmp/orig"
trap 'cp -p "$tmp/orig" "$KAPEL_MUTANT_PATH"; rm -rf "$tmp"' EXIT
from=${KAPEL_MUTANT_CHANGE%% -> *}
to=${KAPEL_MUTANT_CHANGE#* -> }
# The spot is found as typescript_candidates.sh finds it: strings and comments are blanked with characters of the same length,
# words match on word boundaries, compound operators are skipped, and < > - need whitespace on both sides; the swap is then made at that position of the original line.
# When nothing was replaced the script exits 2 without a verdict.
awk -v n="$KAPEL_MUTANT_LINE" -v from="$from" -v to="$to" '
  function blank(s, re, ch,   out, fill) {
    out = ""
    while (match(s, re)) { fill = sprintf("%" RLENGTH "s", ""); gsub(/ /, ch, fill); out = out substr(s, 1, RSTART - 1) fill; s = substr(s, RSTART + RLENGTH) }
    return out s
  }
  function find(s, w,   at, off, pos, before, after) {
    off = 0
    while ((at = index(s, w)) > 0) {
      pos = off + at
      before = substr(s, at - 1, 1)
      after = substr(s, at + length(w), 1)
      if (w ~ /^[A-Za-z]/ ? (before !~ /[A-Za-z0-9_$]/ && after !~ /[A-Za-z0-9_$]/) : (w !~ /^[<>-]$/ || (before ~ /[ \t]/ && after ~ /[ \t]/))) return pos
      off = pos
      s = substr(s, at + 1)
    }
    return 0
  }
  NR == n && !done {
    line = blank($0, "\"[^\"]*\"", "#")
    line = blank(line, "\047[^\047]*\047", "#")
    line = blank(line, "`[^`]*`", "#")
    line = blank(line, "/\\*.*\\*/", " ")
    line = blank(line, "//.*", " ")
    if (from ~ /^[<>+-]$/) line = blank(line, "===|!==|==|!=|<=|>=|=>|<<|>>|\\+\\+|--|\\+=|-=|\\*\\*", "#")
    if (i = find(line, from)) { $0 = substr($0, 1, i - 1) to substr($0, i + length(from)); done = 1 }
  }
  { print }
  END { exit !done }' "$tmp/orig" >"$KAPEL_MUTANT_PATH" || exit 2
npm test >&2
# A failing run (any non-zero code) means the tests caught the mutant; only a pass is a survivor.
[ $? -eq 0 ] && exit 0
exit 1
