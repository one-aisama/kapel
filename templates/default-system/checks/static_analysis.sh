#kapel setting: static_analysis
# Finds the stacks of the folder it runs in by their files and runs a static security analysis for each.
# Rust is analysed with clippy, Python with bandit and TypeScript with eslint.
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
  # Pytest checks with assert, so the test files run apart, with only B101 skipped.
  local file tests=() skip='.svn,CVS,.bzr,.hg,.git,__pycache__,.tox,.eggs,*.egg'
  local report=(-f custom --msg-template "finding: {relpath}:{line} | {test_id} {msg}")
  shopt -s globstar nullglob dotglob
  for file in ./**/*.py; do
    case $file in
      */tests/* | */conftest.py | *_test.py) tests+=("$file") ;;
      *)
        # By its full path: the pattern */test_*.py would also drop the code of a test_* folder.
        [[ ${file##*/} == test_* ]] || continue
        tests+=("$file")
        skip+=,$file
        ;;
    esac
  done
  shopt -u globstar nullglob dotglob
  local exclude=()
  [ ${#tests[@]} -eq 0 ] || exclude=(-x "$skip,*/tests/*,*/conftest.py,*_test.py")
  bandit -q -r . "${exclude[@]}" "${report[@]}"
  [ $? -eq 0 ] || found=1
  [ ${#tests[@]} -gt 0 ] || return
  bandit -q --skip B101 "${report[@]}" "${tests[@]}"
  [ $? -eq 0 ] || found=1
}
typescript_stack() {
  # The project's own eslint comes first, else the prepared one of KAPEL_ESLINT.
  local eslint=node_modules/.bin/eslint config=()
  if [ ! -x "$eslint" ]; then
    eslint=$KAPEL_ESLINT
    if [ -z "$eslint" ] || [ ! -x "$eslint" ]; then
      no_analyser eslint
      return
    fi
    # The default config is for a project that has none of its own.
    compgen -G 'eslint.config.*' >/dev/null || compgen -G '.eslintrc*' >/dev/null ||
      config=(--config "$KAPEL_ESLINT_CONFIG")
  fi
  local out
  # stylish is a formatter that every eslint release has built in; unix left the core in eslint 9.
  out=$("$eslint" . "${config[@]}" --no-color -f stylish 2>&1)
  local code=$?
  local rows
  # A file name stands on its own line, above the indented rows of its findings.
  rows=$(printf '%s\n' "${out//"$PWD/"/}" | sed -nE -e '/^[^[:space:]]/{' -e h -e d -e '}' \
    -e 's/^ +([0-9]+):[0-9]+ +(error|warning) +(.*)$/\1 \3/' -e t\ row -e d -e :row \
    -e 's/^([0-9]+) (.*[^ ])  +([^ ]+)$/\1 [\3] \2/' -e G -e 's/^([0-9]+) (.*)\n(.*)$/finding: \3:\1 | \2/p')
  [ -z "$rows" ] || printf '%s\n' "$rows"
  [ "$code" -ne 0 ] || return 0
  found=1
  [ -z "$rows" ] || return 0
  # A run with no finding row, such as a broken config, says why with its last three lines.
  local line end=()
  while IFS= read -r line; do
    [[ $line =~ [^[:space:]] ]] || continue
    end+=("$line")
    [ ${#end[@]} -le 3 ] || end=("${end[@]:1}")
  done <<<"$out"
  echo "finding: eslint | exit code $code: ${end[*]}"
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
python=0
if [ -f pyproject.toml ] || [ -f setup.py ] || [ -f setup.cfg ] || compgen -G 'requirements*.txt' >/dev/null; then python=1; fi
if [ ! -f Cargo.toml ] && [ "$python" -eq 0 ] && [ ! -f package.json ]; then
  echo 'note: nothing to analyse: no Cargo.toml, pyproject.toml, setup.py, setup.cfg, requirements*.txt or package.json'
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: nothing-to-analyse-static" >>"$KAPEL_TOOL_REPORT"
  exit 69
fi
[ -f Cargo.toml ] && rust_stack
[ "$python" -eq 0 ] || python_stack
[ -f package.json ] && typescript_stack
[ "$found" -eq 0 ] || exit 1
# 69 is the missing-tool exit code, apart from the limiter busy code 78.
[ "$missing" -eq 0 ] || exit 69
exit 0
