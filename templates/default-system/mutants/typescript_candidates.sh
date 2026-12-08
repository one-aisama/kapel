# Prints one path:line:change per simple operator swap on a line of the project's own non-test .ts, .tsx, .js and .jsx files of the folder it runs in; paths are relative to it.
# The swaps are === and !==, < and >=, > and <=, && and ||, true and false, + and -; each swap is listed once per line.
# Quoted strings, template strings, // comments and /* */ on one line are blanked first, and lines starting with /*, * or */ are skipped, so an operator inside them gives nothing.
# < and > and - count only as binary operators with whitespace on both sides, so generics, JSX tags and names like data-testid give nothing. No tool is needed.
find . \( -name '*.ts' -o -name '*.tsx' -o -name '*.js' -o -name '*.jsx' \) -not -path '*/.*' -not -path '*/node_modules/*' \
  -not -path '*/tests/*' -not -path '*/test/*' -not -path '*/__tests__/*' -not -name '*.test.*' -not -name '*.spec.*' |
  LC_ALL=C sort | while IFS= read -r file; do
  awk -v path="${file#./}" '
    function word(w) { return line ~ ("(^|[^A-Za-z0-9_$])" w "([^A-Za-z0-9_$]|$)") }
    function swap(has, change) { if (has) print path ":" NR ":" change }
    {
      line = $0
      if (line ~ /^[ \t]*(\/\*|\*|\*\/)/) next
      gsub(/"[^"]*"/, "\"\"", line)
      gsub(/\047[^\047]*\047/, "\047\047", line)
      gsub(/`[^`]*`/, "``", line)
      gsub(/\/\*.*\*\//, "", line)
      sub(/\/\/.*/, "", line)
      swap(index(line, "==="), "=== -> !==")
      swap(index(line, "!=="), "!== -> ===")
      swap(index(line, "<="), "<= -> >")
      swap(index(line, ">="), ">= -> <")
      gsub(/===|!==|==|!=|<=|>=|=>|<<|>>|\+\+|--|\+=|-=|\*\*/, "##", line)
      swap(line ~ /[ \t]<[ \t]/, "< -> >=")
      swap(line ~ /[ \t]>[ \t]/, "> -> <=")
      swap(index(line, "&&"), "&& -> ||")
      swap(index(line, "||"), "|| -> &&")
      swap(word("true"), "true -> false")
      swap(word("false"), "false -> true")
      swap(index(line, "+"), "+ -> -")
      swap(line ~ /[ \t]-[ \t]/, "- -> +")
    }' "$file"
done
