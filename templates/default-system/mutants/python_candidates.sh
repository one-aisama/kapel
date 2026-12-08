# Prints one path:line:change per simple operator swap on a line of the project's own non-test .py files of the folder it runs in; paths are relative to it.
# The swaps are == and !=, < and >=, > and <=, and and or, True and False, + and -; each swap is listed once per line.
# Quoted strings and comments are blanked first, so an operator inside a quote or a comment gives nothing. No tool is needed.
find . -name '*.py' -not -path '*/.*' -not -path '*/venv/*' -not -path '*/site-packages/*' -not -path '*/tests/*' -not -path '*/test/*' \
  -not -name 'test_*.py' -not -name '*_test.py' -not -name conftest.py | LC_ALL=C sort | while IFS= read -r file; do
  awk -v path="${file#./}" '
    function word(w) { return line ~ ("(^|[^A-Za-z0-9_])" w "([^A-Za-z0-9_]|$)") }
    function swap(has, change) { if (has) print path ":" NR ":" change }
    {
      line = $0
      gsub(/"[^"]*"/, "\"\"", line)
      gsub(/\047[^\047]*\047/, "\047\047", line)
      sub(/#.*/, "", line)
      swap(index(line, "=="), "== -> !=")
      swap(index(line, "!="), "!= -> ==")
      swap(index(line, "<="), "<= -> >")
      swap(index(line, ">="), ">= -> <")
      gsub(/==|!=|<=|>=|<<|>>|->|\+=|-=|\*\*/, "  ", line)
      swap(index(line, "<"), "< -> >=")
      swap(index(line, ">"), "> -> <=")
      swap(word("and"), "and -> or")
      swap(word("or"), "or -> and")
      swap(word("True"), "True -> False")
      swap(word("False"), "False -> True")
      swap(index(line, "+"), "+ -> -")
      swap(index(line, "-"), "- -> +")
    }' "$file"
done
