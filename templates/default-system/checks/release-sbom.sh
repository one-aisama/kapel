#!/bin/bash
#kapel step: release
#kapel setting: release_files
# Writes sbom.json, a CycloneDX 1.5 component list of the locked packages of the working folder (Cargo.lock, package-lock.json, uv.lock or requirements.txt). Without one the list is marked unlocked and holds the prepared packages, else the declared names.
# Reads package.json files: mode "own" prints name and version of each, mode "declared" the names of its third-party dependencies.
json() {
  awk -v mode="$1" '
    function done_file(   t, s, d, colon, key, n, v) {
      while (match(text, /"([^"\\]|\\.)*"|[][{}:,]/)) {
        t=substr(text, RSTART, RLENGTH); text=substr(text, RSTART+RLENGTH)
        if (t == ":") { key[d]=s; colon=1; continue }
        if (t ~ /^"/) {
          s=substr(t, 2, length(t)-2)
          if (colon && d == 1 && key[1] == "name") n=s
          if (colon && d == 1 && key[1] == "version") v=s
          if (mode == "declared" && colon && d == 2 && key[1] ~ /[Dd]ependencies$/ && s !~ /^(file|link|workspace):/) print key[2]
        } else if (t == "{" || t == "[") d++
        else if (t != ",") d--
        colon=0
      }
      if (mode == "own" && n != "" && v != "") print n, v
      text=""
    }
    FNR == 1 { done_file() } {sub(/\r$/, ""); text=text $0 " "} END { done_file() }' "${@:2}"
}
prepared() {
  [ -d .venv ] && find .venv -path '*.dist-info/METADATA' -exec awk '{sub(/\r$/, "")} FNR==1{n=""; head=1} /^$/{head=0} head&&/^Name: /{n=$2} head&&/^Version: /&&n!=""{print n, $2; n=""}' {} +
  [ -d node_modules ] && find node_modules -name package.json | grep -E 'node_modules/(@[^/]+/)?[^/@.][^/]*/package\.json$' |
    while IFS= read -r f; do json own "$f"; done
}
declared() {
  [ -f package.json ] && json declared package.json
  [ -f pyproject.toml ] && awk '
    function name(s) { if (match(s, /^[A-Za-z0-9_.-]+/)) print substr(s, 1, RLENGTH) }
    {sub(/\r$/, "")}
    !list && /^[ \t]*\[/ { h=$0; gsub(/^[ \t]*\[+|\].*$/, "", h); next }
    !list && ((h == "project" && /^[ \t]*dependencies[ \t]*=/) || ((h == "project.optional-dependencies" || h == "dependency-groups") && /=[ \t]*\[/)) { list=1; sub(/^[^=]*=/, "") }
    list { gsub(/\{[^}]*\}/, ""); while (match($0, /"[^"]*"|\047[^\047]*\047|#.*|\]/)) { t=substr($0, RSTART, RLENGTH); $0=substr($0, RSTART+RLENGTH); if (t == "]") list=0; else if (t !~ /^#/) name(substr(t, 2)) } next }
    h ~ /^tool\.poetry\.(group\.[^.]+\.)?(dev-)?dependencies$/ && /^[ \t]*[A-Za-z0-9_.-]+[ \t]*=/ && !/[{,][ \t]*path[ \t]*=/ { if ($1 !~ /^python(=|$)/) name($1) }' pyproject.toml
  [ -f Cargo.toml ] && awk '
    {sub(/\r$/, "")}
    /^[ \t]*\[/ {
      h=$0; gsub(/^[ \t]*\[+|\].*$/, "", h); table=""; plain=(h ~ /^(workspace\.|target\..*\.)?(dev-|build-)?dependencies$/)
      if (h ~ /^(workspace\.|target\..*\.)?(dev-|build-)?dependencies\.[^.]+$/) { table=h; sub(/.*\./, "", table); gsub(/"/, "", table); dep[table]=1 }
      next
    }
    (plain || table != "") && /^[ \t]*[A-Za-z0-9_."-]+[ \t]*=/ {
      k=table
      if (plain) { k=$0; sub(/[ \t]*=.*/, "", k); gsub(/^[ \t]+|"/, "", k); sub(/\..*/, "", k); dep[k]=1 }
      if (/(^|[{,.])[ \t]*path[ \t]*=/) own[k]=1
      if (match($0, /(^|[{,.])[ \t]*package[ \t]*=[ \t]*"[^"]*/)) { r=substr($0, RSTART, RLENGTH); sub(/.*"/, "", r); real[k]=r }
    }
    END { for (k in dep) if (!(k in own)) print (k in real ? real[k] : k) }' Cargo.toml
}
meta=''
if [ -f Cargo.lock ]; then
  pairs=$(awk '{sub(/\r$/, "")} /^name = /{gsub(/"/, "", $3); n=$3} /^version = /{gsub(/"/, "", $3); if (n != "") print n, $3; n=""}' Cargo.lock)
elif [ -f package-lock.json ]; then
  pairs=$(awk '{sub(/\r$/, "")} /"node_modules\/[^"]*": *\{/{n=$1; gsub(/[":{]/, "", n); sub(/.*node_modules\//, "", n)} /^ *"version":/&&n!=""{v=$2; gsub(/[",]/, "", v); print n, v; n=""}' package-lock.json)
elif [ -f uv.lock ]; then
  pairs=$(awk 'function out(){if (n != "" && v != "" && !own) print n, v; n=v=""; own=0} {sub(/\r$/, "")} /^\[/{out(); p=($0 == "[[package]]")} p&&/^name = /{gsub(/"/, "", $3); n=$3} p&&/^version = /{gsub(/"/, "", $3); v=$3} p&&/^source = \{ *(editable|virtual) *=/{own=1} END{out()}' uv.lock)
elif [ -f requirements.txt ]; then
  pairs=$(awk -F'==' '{sub(/\r$/, "")} /^[A-Za-z0-9_.-]+==/{v=$2; sub(/[ ;#].*/, "", v); print $1, v}' requirements.txt)
else
  pairs=$(prepared | LC_ALL=C sort -u)
  [ -n "$pairs" ] || pairs=$(declared | LC_ALL=C sort -u)
  meta='\n  "metadata": {"properties": [{"name": "kapel:lock", "value": "unlocked"}]},'
  echo 'note: no lock file (Cargo.lock, package-lock.json, uv.lock or requirements.txt): sbom.json is marked unlocked'
fi
{
  printf '{\n  "bomFormat": "CycloneDX",\n  "specVersion": "1.5",\n  "version": 1,'
  printf '%b\n  "components": [' "$meta"
  printf '%s\n' "$pairs" | awk 'NF{printf "%s\n    {\"type\": \"library\", \"name\": \"%s\"%s}", (c++ ? "," : ""), $1, (NF > 1 ? ", \"version\": \"" $2 "\"" : "")}'
  printf '\n  ]\n}\n'
} > sbom.json
echo 'file: sbom.json'
