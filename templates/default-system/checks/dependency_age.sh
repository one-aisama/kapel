#kapel setting: dependency_audit
# Reads the registry-sourced packages of the Cargo.lock, uv.lock, package-lock.json and requirements*.txt files and refuses dependencies missing from the registry list or too new.
# With dependencies and no prepared list the check gives no result. The list is a file named by KAPEL_REGISTRY_LIST with lines package|version|published (seconds since 1970).
# KAPEL_REGISTRY_LIST_KEPT=1 marks an older kept list: a package it lacks cannot be judged.
list="${KAPEL_REGISTRY_LIST:-}"
days="${KAPEL_SETTING_NEW_DEPENDENCY_MIN_AGE_DAYS:-7}"
# Prints "package version line" for each dependency of a file.
dependencies() {
  case "$1" in
    */package-lock.json)
      # npm writes one member a line, in the indentation of the project: the first line of an entry gives it.
      awk '{sub(/\r$/, ""); match($0, /^[ \t]*/); d=RLENGTH; t=substr($0, d+1)}
        t ~ /^"([^"]*\/)?node_modules\/[^"]+": *\{$/{split(t, q, "\""); n=q[2]; sub(/.*node_modules\//, "", n); v=""; k=0; i=d; m=-1; l=NR; next}
        n!=""&&m<0{m=d}
        n!=""&&d==m&&t~/^"(name|version)":/{split(t, q, "\""); if (q[2]=="name") n=q[4]; else v=q[4]}
        n!=""&&d==m&&(t~/^"link": *true/||t~/^"resolved": *"(git|file:)/){k=1}
        n!=""&&d==i&&t~/^\}/{if (v!=""&&!k) print n, v, l; n=""}' "$1" ;;
    *Cargo.lock|*/uv.lock)
      awk '{sub(/\r$/, "")} /^\[\[package\]\]/{n=""; v=""} /^name = /{gsub(/"/, "", $3); n=$3; l=NR} /^version = /{gsub(/"/, "", $3); v=$3} /^source = ("registry\+|\{ registry = )/&&n!=""&&v!=""{print n, v, l}' "$1" ;;
    *)
      awk -F'==' '{sub(/\r$/, "")} /^[A-Za-z0-9_.-]+==/{v=$2; sub(/[ ;#].*/, "", v); print $1, v, NR}' "$1" ;;
  esac
}
# 69 is the missing-tool exit code: no result.
no_result() {
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: registry-list" >>"$KAPEL_TOOL_REPORT"
  exit 69
}
# Prints the third-party packages a manifest declares; path and workspace ones are the project's own.
declares() {
  case "$1" in
    */setup.cfg)
      awk 'function name(v) { sub(/^[ \t]+/, "", v); if (v~/^file:/) print "dynamic dependencies"
            else if (match(v, /^[A-Za-z0-9_.-]+/)) print substr(v, 1, RLENGTH) }
        {sub(/\r$/, "")} /^[ \t]*([#;]|$)/{next}
        /^\[/{s=$0; a=0; next}
        a&&/^[ \t]/{name($0); next}
        {a=0} s~/^\[options\]/&&/^install_requires[ \t]*[=:]/{a=1; v=$0; sub(/^[^=:]*[=:]/, "", v); name(v)}' "$1" ;;
    */package.json)
      tr -d '\r\n' < "$1" | grep -oE '"(d|devD|optionalD|peerD)ependencies"[[:space:]]*:[[:space:]]*\{[^}]*\}' |
        sed 's/^[^{]*{//' | grep -oE '"[^"]*"[[:space:]]*:[[:space:]]*"[^"]*"' | grep -vE ':[[:space:]]*"(file|link|workspace):' | cut -d'"' -f2 ;;
    *)
      awk 'function names(v) { while (match(v, /"[^"]*"|\047[^\047]*\047/)) { p=substr(v, RSTART+1, RLENGTH-2); v=substr(v, RSTART+RLENGTH)
            if (match(p, /^[A-Za-z0-9_.-]+/)) print substr(p, 1, RLENGTH) } }
        function array(v) { gsub(/\{[^}]*\}/, "", v); names(v); gsub(/"[^"]*"|\047[^\047]*\047/, "", v); sub(/#.*/, "", v); a=(v!~/\]/) }
        function table() { if (one!=""&&!own) print one; one="" }
        {sub(/\r$/, "")} /^[ \t]*(#|$)/{next}
        a{array($0); next}
        /^[ \t]*\[/{table(); s=$0; sub(/#.*/, "", s); gsub(/[][ \t]/, "", s); own=0
          if (s~/(^|\.)(dev-|build-)?dependencies\.[^.]+$/) {one=s; sub(/.*\./, "", one); gsub(/["\047]/, "", one)}
          many=(s~/(^|\.)(dev-|build-)?dependencies$/); next}
        {mine=($0~/(^|[{,. \t])path[ \t]*=/ || $0~/workspace[ \t]*=[ \t]*true/)}
        one!=""&&mine{own=1}
        many&&!mine&&/^[ \t]*["\047]?[A-Za-z0-9_-]+["\047]?(\.[A-Za-z_-]+)?[ \t]*=/{k=$0; sub(/[ \t]*=.*/, "", k); gsub(/[ \t"\047]/, "", k); sub(/\..*/, "", k); if (k!="python") print k}
        s=="project"&&/^[ \t]*dynamic[ \t]*=.*["\047]dependencies/{print "dynamic dependencies"}
        (s=="project"&&/^[ \t]*dependencies[ \t]*=/) || (s=="tool.uv"&&/^[ \t]*dev-dependencies[ \t]*=/) || ((s=="project.optional-dependencies"||s=="dependency-groups")&&/=[ \t]*\[/){
          v=$0; sub(/^[^=]*=/, "", v); array(v)}
        END{table()}' "$1" ;;
  esac
}
# With no file and no manifest to judge the check gives no result.
nothing_to_analyse() {
  echo 'note: nothing to analyse: no Cargo.lock, uv.lock, package-lock.json or requirements*.txt'
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: nothing-to-analyse-dependencies" >>"$KAPEL_TOOL_REPORT"
  exit 69
}
# Succeeds when a lock, requirements file or Python manifest declares packages or an explicit dependency list.
declared() {
  while IFS= read -r -d '' file; do
    case "$file" in
      *Cargo.lock) grep -q '^source = ' "$file" && return 0 ;;
      */uv.lock) grep -qE '^source = (\{ (registry|git|url) |"(registry|git)\+)' "$file" && return 0 ;;
      # An old lock lists no node_modules entry: it is reported as unread further down.
      */package-lock.json)
        { grep -q 'node_modules/' "$file" || ! grep -qE '"lockfileVersion": *[23]' "$file"; } && return 0 ;;
      */pyproject.toml|*/setup.cfg)
        [ -n "$(declares "$file")" ] && return 0
        awk '{sub(/\r$/, "")} /^[ \t]*\[/{s=$0; sub(/[#;].*/, "", s); gsub(/[][ \t]/, "", s); if (s=="tool.poetry.dependencies") f=1; next}
          (s=="project"&&/^[ \t]*dependencies[ \t]*=/) || (s=="options"&&/^install_requires[ \t]*[=:]/){f=1}
          END{exit !f}' "$file" && return 0 ;;
      *) grep -qE '^[[:space:]]*([A-Za-z0-9]|(-e|--editable)[ =]+[a-z+]+:)' "$file" && return 0 ;;
    esac
  done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' -o -name pyproject.toml -o -name setup.cfg \) -type f -not -path '*/target/*' -not -path '*/.git/*' -not -path '*/node_modules/*' -print0)
  return 1
}
# setup.py is never run: what only it may declare cannot be judged.
if [ -n "$(find . -name setup.py -type f -not -path '*/target/*' -not -path '*/.git/*' -not -path '*/node_modules/*')" ] && ! declared; then
  echo 'note: dependencies declared only in setup.py'
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: nothing-to-analyse-dependencies" >>"$KAPEL_TOOL_REPORT"
  exit 69
fi
unread_result() {
  [ -z "$KAPEL_TOOL_REPORT" ] || echo "missing-tool: nothing-to-analyse-dependencies" >>"$KAPEL_TOOL_REPORT"
  exit 69
}
if [ -z "$(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -type f -not -path '*/target/*' -not -path '*/.git/*')" ]; then
  manifests=0
  unchecked=''
  while IFS= read -r -d '' file; do
    unchecked+="$(declares "$file")"$'\n'
    manifests=$((manifests + 1))
  done < <(find . \( -name Cargo.toml -o -name pyproject.toml -o -name setup.cfg -o -name package.json \) -type f -not -path '*/target/*' -not -path '*/.git/*' -not -path '*/node_modules/*' -print0)
  [ "$manifests" -gt 0 ] || nothing_to_analyse
  unchecked=$(printf '%s' "$unchecked" | sed '/^$/d' | sort -u | paste -sd ' ' -)
  if [ -n "$unchecked" ]; then
    echo "note: 0 packages checked: no lock file prepared, unchecked: $unchecked"
    unread_result
  else
    echo "note: 0 packages checked: no third-party dependency in $manifests manifest(s)"
  fi
  exit 0
fi
# A lock file git does not track was resolved by the gate prepare: it is judged like any other.
while IFS= read -r -d '' file; do
  git rev-parse --is-inside-work-tree >/dev/null 2>&1 || break
  git ls-files --error-unmatch -- "$file" >/dev/null 2>&1 && continue
  echo 'note: unlocked: versions as prepared by the gate'
  break
done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json \) -type f -not -path '*/target/*' -not -path '*/.git/*' -not -path '*/node_modules/*' -print0 | sort -z)
# Only lock files of version 2 or 3, written line by line, list the node_modules entries: the others cannot be read.
unread=0
while IFS= read -r -d '' file; do
  grep -qE '^[[:space:]]*"lockfileVersion": *[23]' "$file" && continue
  echo "note: $file has no list of node_modules entries, its packages were not checked"
  unread=1
done < <(find . -name package-lock.json -type f -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
if [ -z "$list" ]; then
  while IFS= read -r -d '' file; do
    if [ -f "$file" ] && [ -n "$(dependencies "$file")" ]; then
      echo 'note: dependency age not checked: no registry list prepared'
      no_result
    fi
  done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
  [ "$unread" = 0 ] || unread_result
  echo 'note: 0 packages checked'
  exit 0
fi
if [ ! -r "$list" ] || [ -d "$list" ]; then
  echo 'finding: - | registry list unreadable'
  exit 1
fi
now=$(date +%s)
found=0
unjudged=0
checked=0
while IFS= read -r -d '' file; do
  [ -f "$file" ] || continue
  while read -r name version line; do
    if [ -z "$days" ] || [ -n "${days//[0-9]/}" ]; then
      echo "finding: - | the age limit $days is not a whole number of days"
      exit 1
    fi
    checked=$((checked + 1))
    published=''
    while IFS='|' read -r pkg ver time || [ -n "$pkg" ]; do
      if [ "$pkg" = "$name" ] && [ "$ver" = "$version" ]; then
        published="$time"
        break
      fi
    done < <(tr -d '\r' < "$list")
    if [ -z "$published" ] && [ "$KAPEL_REGISTRY_LIST_KEPT" = 1 ]; then
      echo "note: $name $version is not in the older kept registry list"
      unjudged=1
    elif [ -z "$published" ]; then
      echo "finding: $file:$line | $name $version is not in the registry list"
      found=1
    elif [ -n "${published//[0-9]/}" ]; then
      echo "finding: $file:$line | $name $version has a publication time that is not a number"
      found=1
    elif [ $(( now - published )) -lt $(( days * 86400 )) ]; then
      case " $KAPEL_ACCEPTED_DEPENDENCIES " in
        *" $name@$version "*) echo "note: $name $version is accepted by the owner" ;;
        *) echo "finding: $file:$line | $name $version is newer than $days days"
           found=1 ;;
      esac
    fi
  done < <(dependencies "$file")
done < <(find . \( -name Cargo.lock -o -name uv.lock -o -name package-lock.json -o -name 'requirements*.txt' \) -not -path '*/target/*' -not -path '*/.git/*' -print0 | sort -z)
[ "$found" = 0 ] && [ "$unjudged" = 1 ] && no_result
[ "$found" = 0 ] && [ "$unread" = 1 ] && unread_result
[ "$found" = 1 ] || echo "note: $checked packages checked"
exit "$found"
