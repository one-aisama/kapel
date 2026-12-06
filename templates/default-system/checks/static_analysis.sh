#kapel setting: static_analysis
# Finds the stacks of the folder it runs in by their files and runs a static security analysis for each.
# Rust is analysed with clippy, Python with bandit and TypeScript with the project's own eslint.
found=0
# Prints the finding for a stack whose analyser is missing; the argument is the stack name.
no_analyser() {
  echo "finding: - | no analyser for $1"
  found=1
}
python_stack() {
  if ! command -v bandit >/dev/null 2>&1; then
    no_analyser python
    return
  fi
  bandit -q -r . -f custom --msg-template "finding: {relpath}:{line} | {test_id} {msg}"
  [ $? -eq 0 ] || found=1
}
typescript_stack() {
  if [ ! -x node_modules/.bin/eslint ]; then
    no_analyser typescript
    return
  fi
  local out
  out=$(node_modules/.bin/eslint . -f unix 2>&1)
  local code=$?
  printf '%s\n' "$out" | sed -nE 's/ \[[^]]*\]$//; s/^([^:[:space:]]+):([0-9]+):[0-9]+: (.*)$/finding: \1:\2 | \3/p'
  [ "$code" -eq 0 ] || found=1
}
rust_stack() {
  local out
  out=$(cargo clippy --locked --offline --all-targets --message-format short -- -D clippy::correctness -D clippy::suspicious 2>&1)
  local code=$?
  printf '%s\n' "$out" | sed -nE 's/^([^:[:space:]]+):([0-9]+):[0-9]+: (.*)$/finding: \1:\2 | \3/p'
  [ "$code" -eq 0 ] || found=1
}
[ -f Cargo.toml ] && rust_stack
if [ -f pyproject.toml ] || [ -f requirements.txt ]; then python_stack; fi
[ -f package.json ] && typescript_stack
exit "$found"
