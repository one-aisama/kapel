#kapel setting: secret_search
# Looks for possible secrets in the tracked files of the folder it runs in.
# Prints the place of each finding, never the line or the value. A line with kapel-allow-secret is skipped.
found=0
begin='-----BEGIN'
key=' PRIVATE KEY'
flags=(-E -E -E -iE)
names=('private-key' 'cloud-access-key' 'token-prefix' 'quoted-assignment')
patterns=(
  "$begin"'( [A-Z0-9]+)*'"$key"
  'AKIA[0-9A-Z]{16}'
  '(ghp_|sk-)[A-Za-z0-9_]{20,}'
  "[A-Za-z0-9_]*(password|secret|token|api_key)[A-Za-z0-9_]*[\"']?[[:space:]]*[:=]+[[:space:]]*[\"'][^\"']{12,}[\"']"
)
while IFS= read -r -d '' file; do
  [ -f "$file" ] || continue
  [ "$(wc -c < "$file")" -le 1048576 ] || continue
  for i in 0 1 2 3; do
    while IFS= read -r number; do
      echo "finding: $file:$number | possible secret (${names[$i]})"
      found=1
    done < <(grep -nI "${flags[$i]}" -e "${patterns[$i]}" -- "$file" | grep -v 'kapel-allow-secret' | cut -d: -f1)
  done
done < <(git ls-files -z)
exit "$found"
