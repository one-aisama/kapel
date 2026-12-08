# Prints one path:line per covered line of the project's own non-test .ts, .tsx, .js and .jsx files of the folder it runs in; paths are relative to it.
# Runs the project's test script under c8 (c8 --reporter=lcovonly --reports-dir DIR --temp-directory DIR npm test).
# Needs c8: one on PATH, else one npx finds in the project; when it is missing the script notes it, reports the tool and exits 69.
if command -v c8 >/dev/null 2>&1; then
  c8cmd=c8
elif npx --no-install c8 --version >/dev/null 2>&1; then
  c8cmd="npx --no-install c8"
else
  echo "note: c8 is missing, no coverage was measured"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: c8" >>"$KAPEL_TOOL_REPORT"
  # 69 is the missing-tool exit code.
  exit 69
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# A failing test run still leaves its coverage data, so the exit code of the tests is not read.
$c8cmd --reporter=lcovonly --reports-dir="$tmp/report" --temp-directory="$tmp/data" npm test >&2
awk -F'[:,]' -v root="$(pwd)/" '
  $1 == "SF" {
    file = $2
    if (index(file, root) == 1) file = substr(file, length(root) + 1)
    skip = file ~ /^\// || file ~ /(^|\/)(node_modules|tests?|__tests__)\// || file ~ /\.(test|spec)\.[^\/]*$/ || file !~ /\.(ts|tsx|js|jsx)$/
  }
  $1 == "DA" && !skip && $3 + 0 > 0 { print file ":" $2 }' "$tmp/report/lcov.info"
