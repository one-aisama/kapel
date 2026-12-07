#!/bin/bash
#kapel step: release
#kapel setting: release_files
# Writes sbom.json, a CycloneDX 1.5 component list of the locked packages of the working folder (Cargo.lock, package-lock.json, uv.lock or requirements.txt).
if [ -f Cargo.lock ]; then
  pairs=$(awk '{sub(/\r$/, "")} /^name = /{gsub(/"/, "", $3); n=$3} /^version = /{gsub(/"/, "", $3); if (n != "") print n, $3; n=""}' Cargo.lock)
elif [ -f package-lock.json ]; then
  pairs=$(awk '{sub(/\r$/, "")} /"node_modules\/[^"]*": *\{/{n=$1; gsub(/[":{]/, "", n); sub(/.*node_modules\//, "", n)} /^ *"version":/&&n!=""{v=$2; gsub(/[",]/, "", v); print n, v; n=""}' package-lock.json)
elif [ -f uv.lock ]; then
  pairs=$(awk 'function out(){if (n != "" && v != "" && !own) print n, v; n=v=""; own=0} {sub(/\r$/, "")} /^\[/{out(); p=($0 == "[[package]]")} p&&/^name = /{gsub(/"/, "", $3); n=$3} p&&/^version = /{gsub(/"/, "", $3); v=$3} p&&/^source = \{ *(editable|virtual) *=/{own=1} END{out()}' uv.lock)
elif [ -f requirements.txt ]; then
  pairs=$(awk -F'==' '{sub(/\r$/, "")} /^[A-Za-z0-9_.-]+==/{v=$2; sub(/[ ;#].*/, "", v); print $1, v}' requirements.txt)
else
  echo 'finding: - | no lock file found: expected Cargo.lock, package-lock.json, uv.lock or requirements.txt'
  exit 1
fi
{
  printf '{\n  "bomFormat": "CycloneDX",\n  "specVersion": "1.5",\n  "version": 1,\n  "components": ['
  printf '%s\n' "$pairs" | awk 'NF==2{printf "%s\n    {\"type\": \"library\", \"name\": \"%s\", \"version\": \"%s\"}", (c++ ? "," : ""), $1, $2}'
  printf '\n  ]\n}\n'
} > sbom.json
echo 'file: sbom.json'
