#!/bin/bash
#kapel step: gate
#kapel setting: locked_build
# Refuses a build that does not follow a committed lock file: the file must be there and the strict mode must accept it.
# Rust: Cargo.lock. TypeScript: package-lock.json. Python: uv.lock. A project without a committed one is built unlocked and is green.
# Committed means git tracks the file; outside a git work tree an existing lock file counts as committed.
committed() {
  if git rev-parse --is-inside-work-tree > /dev/null 2>&1; then
    git ls-files --error-unmatch "$1" > /dev/null 2>&1
  else
    [ -f "$1" ]
  fi
}
found=0
if [ -f Cargo.toml ] && committed Cargo.lock; then
  if [ ! -f Cargo.lock ]; then
    echo 'finding: Cargo.lock | the committed lock file Cargo.lock is missing next to Cargo.toml'
    found=1
  elif ! cargo metadata --locked --offline --format-version 1 > /dev/null 2>&1; then
    echo 'finding: Cargo.lock | cargo metadata --locked --offline refuses the lock file'
    found=1
  fi
fi
if [ -f package.json ] && committed package-lock.json; then
  if [ ! -f package-lock.json ]; then
    echo 'finding: package-lock.json | the committed lock file package-lock.json is missing next to package.json'
    found=1
  elif ! npm ci --dry-run --offline > /dev/null 2>&1; then
    echo 'finding: package-lock.json | npm ci --dry-run --offline refuses the lock file'
    found=1
  fi
fi
if [ -f pyproject.toml ] && committed uv.lock; then
  if [ ! -f uv.lock ]; then
    echo 'finding: uv.lock | the committed lock file uv.lock is missing next to pyproject.toml'
    found=1
  elif ! uv lock --check > /dev/null 2>&1; then
    echo 'finding: uv.lock | uv lock --check refuses the lock file'
    found=1
  fi
fi
exit "$found"
