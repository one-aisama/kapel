#kapel setting: static_analysis
# Finds the stacks of the folder it runs in by their files and runs a static security analysis for each.
# Rust is analysed with clippy, Python with bandit and TypeScript with the project's own eslint.
found=0
missing=0
# Notes a stack whose analyser is missing, not a finding; the argument is the tool name.
no_analyser() {
  echo "note: $1 is not installed, its stack was not analysed"
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: $1" >>"$KAPEL_TOOL_REPORT"
  missing=1
}
python_stack() {
  if ! command -v bandit >/dev/null 2>&1; then
    no_analyser bandit
    return
  fi
  bandit -q -r . -f custom --msg-template "finding: {relpath}:{line} | {test_id} {msg}"
  [ $? -eq 0 ] || found=1
}
typescript_stack() {
  if [ ! -x node_modules/.bin/eslint ]; then
    no_analyser eslint
    return
  fi
  local out
  out=$(node_modules/.bin/eslint . -f unix 2>&1)
  local code=$?
  printf '%s\n' "$out" | sed -nE 's/ \[[^]]*\]$//; s/^([^:[:space:]]+):([0-9]+):[0-9]+: (.*)$/finding: \1:\2 | \3/p'
  [ "$code" -eq 0 ] || found=1
}
rust_stack() {
  local out locked=
  # A project without a committed lock file is built unlocked.
  [ -f Cargo.lock ] && locked=--locked
  out=$(cargo clippy $locked --offline --all-targets --message-format short -- -D clippy::correctness -D clippy::suspicious 2>&1)
  local code=$?
  if [ "$code" -eq 127 ] || [[ "$out" == *"no such command"* ]] || [[ "$out" == *"is not installed for the toolchain"* ]]; then
    no_analyser cargo-clippy
    return
  fi
  printf '%s\n' "$out" | sed -nE 's/^([^:[:space:]]+):([0-9]+):[0-9]+: (.*)$/finding: \1:\2 | \3/p'
  [ "$code" -eq 0 ] || found=1
}
[ -f Cargo.toml ] && rust_stack
if [ -f pyproject.toml ] || [ -f requirements.txt ]; then python_stack; fi
[ -f package.json ] && typescript_stack
[ "$found" -eq 0 ] || exit 1
# 69 is the missing-tool exit code, apart from the limiter busy code 78.
[ "$missing" -eq 0 ] || exit 69
exit 0
