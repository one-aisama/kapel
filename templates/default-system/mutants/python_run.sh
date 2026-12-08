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
awk -v n="$KAPEL_MUTANT_LINE" -v from="$from" -v to="$to" '
  NR == n && (i = index($0, from)) { $0 = substr($0, 1, i - 1) to substr($0, i + length(from)) }
  { print }' "$tmp/orig" >"$KAPEL_MUTANT_PATH"
python -m pytest -x -q >&2
# A failing run (any non-zero code) means the tests caught the mutant; only a pass is a survivor.
[ $? -eq 0 ] && exit 0
exit 1
