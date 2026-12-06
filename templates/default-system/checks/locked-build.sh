#!/bin/bash
#kapel step: gate
#kapel setting: locked_build
# Refuses a build that does not follow a committed lock file: the lock file must exist and the strict mode must accept it.
# Rust: Cargo.toml needs Cargo.lock. TypeScript: package.json needs package-lock.json. Python: pyproject.toml needs uv.lock. No stack file is green.
found=0
if [ -f Cargo.toml ]; then
  if [ ! -f Cargo.lock ]; then
    echo 'finding: Cargo.lock | the lock file Cargo.lock is missing next to Cargo.toml'
    found=1
  elif ! cargo metadata --locked --offline --format-version 1 > /dev/null 2>&1; then
    echo 'finding: Cargo.lock | cargo metadata --locked --offline refuses the lock file'
    found=1
  fi
fi
if [ -f package.json ]; then
  if [ ! -f package-lock.json ]; then
    echo 'finding: package-lock.json | the lock file package-lock.json is missing next to package.json'
    found=1
  elif ! npm ci --dry-run --offline > /dev/null 2>&1; then
    echo 'finding: package-lock.json | npm ci --dry-run --offline refuses the lock file'
    found=1
  fi
fi
if [ -f pyproject.toml ]; then
  if [ ! -f uv.lock ]; then
    echo 'finding: uv.lock | the lock file uv.lock is missing next to pyproject.toml'
    found=1
  elif ! uv lock --check > /dev/null 2>&1; then
    echo 'finding: uv.lock | uv lock --check refuses the lock file'
    found=1
  fi
fi
exit "$found"
