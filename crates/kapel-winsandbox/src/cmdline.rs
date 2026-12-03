//! The command line and the environment block of a Windows process, built in plain Rust on every system (R-077, R-133).

use std::io;

/// One command line from `args`, quoted so that the usual Windows rules split it back into the same arguments. The
/// first argument is the program, whose path can hold no quote. An argument with a zero is an error.
pub fn command_line<S: AsRef<str>>(args: &[S]) -> io::Result<String> {
    let mut line = String::new();
    for (index, arg) in args.iter().enumerate() {
        let arg = arg.as_ref();
        if arg.contains('\0') {
            return Err(invalid("an argument holds a zero"));
        }
        if index > 0 {
            line.push(' ');
        }
        if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
            line.push_str(arg);
            continue;
        }
        line.push('"');
        // Backslashes are literal unless a quote follows them: then each is doubled.
        let mut backslashes = 0;
        for c in arg.chars() {
            if c == '"' {
                // The run before the quote is written once more, and one backslash escapes the quote itself.
                line.extend(std::iter::repeat_n('\\', backslashes + 1));
            }
            backslashes = if c == '\\' { backslashes + 1 } else { 0 };
            line.push(c);
        }
        // The closing quote follows the last run.
        line.extend(std::iter::repeat_n('\\', backslashes));
        line.push('"');
    }
    Ok(line)
}

/// The UTF-16 environment block of `vars`, pairs of name and value: `name=value` entries sorted by name ignoring
/// ASCII case, each ended by a zero, and one more zero at the end. An error never repeats a name or a value.
pub fn environment_block<S: AsRef<str>>(vars: &[(S, S)]) -> io::Result<Vec<u16>> {
    let mut sorted: Vec<(&str, &str)> = vars.iter().map(|(n, v)| (n.as_ref(), v.as_ref())).collect();
    sorted.sort_by_key(|(name, _)| name.to_ascii_uppercase());
    let mut block = Vec::new();
    for (name, value) in sorted {
        if name.is_empty() || name.contains(['=', '\0']) {
            return Err(invalid("a variable name is empty or holds '=' or a zero"));
        }
        if value.contains('\0') {
            return Err(invalid("a variable value holds a zero"));
        }
        block.extend(name.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(value.encode_utf16());
        block.push(0);
    }
    // A block with no entry still ends with two zeros.
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    Ok(block)
}

fn invalid(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_arguments_are_joined_as_they_are() {
        let line = command_line(&["tool.exe", "-v", r"C:\dir\", r"a\\b"]).unwrap();
        assert_eq!(line, r"tool.exe -v C:\dir\ a\\b");
    }

    #[test]
    fn quotes_and_the_backslashes_before_them_are_escaped() {
        let cases = [
            ("", r#""""#),
            ("a b", r#""a b""#),
            ("a\tb", "\"a\tb\""),
            (r#"say "hi""#, r#""say \"hi\"""#),
            (r#"a\"b"#, r#""a\\\"b""#),
            (r#"a\\"#, r"a\\"),
            (r"C:\my dir\", r#""C:\my dir\\""#),
            (r"a\b c", r#""a\b c""#),
        ];
        for (arg, quoted) in cases {
            assert_eq!(command_line(&[arg]).unwrap(), quoted, "{arg:?}");
        }
        assert!(command_line(&["a\0b"]).is_err());
    }

    #[test]
    fn the_block_is_sorted_ignoring_case_and_ends_with_two_zeros() {
        let block = environment_block(&[("b", "2"), ("A_B", ""), ("ab", "x=é"), ("C", "3")]).unwrap();
        let text = String::from_utf16(&block).unwrap();
        assert_eq!(text, "ab=x=é\0A_B=\0b=2\0C=3\0\0");
        assert_eq!(environment_block::<&str>(&[]).unwrap(), [0, 0]);
    }

    #[test]
    fn a_bad_name_or_value_is_an_error_that_hides_the_value() {
        for (name, value) in [("", "v"), ("a=b", "v"), ("a\0", "v"), ("a", "secret\0")] {
            let error = environment_block(&[(name, value)]).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{name:?}");
            assert!(!error.to_string().contains("secret"));
        }
    }
}
