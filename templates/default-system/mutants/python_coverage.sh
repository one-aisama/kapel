# Prints one path:line per covered line of the project's own non-test .py files of the folder it runs in; paths are relative to it.
# Runs the tests under coverage.py (coverage run -m pytest) and reads the lcov output of coverage lcov.
# Needs coverage, as a module of python or as a command; when it is missing the script notes it, reports the tool and exits 69.
if python -m coverage --version >/dev/null 2>&1; then
  cover() { python -m coverage "$@"; }
elif coverage --version >/dev/null 2>&1; then
  cover() { coverage "$@"; }
else
  echo "note: coverage is missing, no coverage was measured"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: coverage" >>"$KAPEL_TOOL_REPORT"
  # 69 is the missing-tool exit code.
  exit 69
fi
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export COVERAGE_FILE="$tmp/data"
# A failing test run still leaves its coverage data, so the exit code of pytest is not read.
cover run --source=. -m pytest -q >&2
cover lcov -o "$tmp/lcov" >/dev/null 2>&1
awk -F'[:,]' -v root="$(pwd)/" '
  $1 == "SF" {
    file = $2
    if (index(file, root) == 1) file = substr(file, length(root) + 1)
    skip = file ~ /^\// || file ~ /(^|\/)(\.venv|venv|site-packages|tests?)\// || file ~ /(^|\/)(test_[^\/]*|[^\/]*_test|conftest)\.py$/ || file !~ /\.py$/
  }
  $1 == "DA" && !skip && $3 + 0 > 0 { print file ":" $2 }' "$tmp/lcov"
