//! Entries leave the principles file by content, on the device's current file for a remote project (R-113, R-051).

use std::path::Path;

use toml_edit::DocumentMut;

use crate::remotefile;
use crate::steprun::Mirror;

pub(crate) const FILE: &str = ".kapel/template/principles.toml";
const FIRST_WORDS: usize = 6;

pub(crate) fn first_words(text: &str) -> String {
    let words: Vec<&str> = text.split_whitespace().take(FIRST_WORDS).collect();
    words.join(" ")
}

fn named(error: impl std::fmt::Display) -> String {
    format!("{FILE}: {error}")
}

/// The document without one entry for each of `out`, the last equal one first, and those of `out` it does not hold.
fn without<'a>(text: &str, out: &'a [String]) -> Result<(String, Vec<&'a String>), String> {
    let mut document = text.parse::<DocumentMut>().map_err(named)?;
    let list = document.get_mut("principles").and_then(|item| item.as_array_mut());
    let list = list.ok_or_else(|| named("no list of principles"))?;
    let mut gone = Vec::new();
    for asked in out {
        let found = list
            .iter()
            .enumerate()
            .filter(|(_, v)| v.as_str() == Some(asked.as_str()));
        match found.map(|(at, _)| at).last() {
            Some(at) => drop(list.remove(at)),
            None => gone.push(asked),
        }
    }
    Ok((document.to_string(), gone))
}

/// Leaves `out` out of the file the session works on; gives the first words of the entries no longer there.
pub(crate) fn leave_out(repo: &Path, mirror: &Mirror, out: &[String]) -> Result<Vec<String>, String> {
    let local = repo.join(FILE);
    let device = mirror.as_ref().map(|(remote, from)| (remote, format!("{from}/{FILE}")));
    let text = match &device {
        Some((remote, path)) => {
            let bytes = remotefile::get(remote, path)?.ok_or_else(|| named("missing on the device"))?;
            String::from_utf8(bytes).map_err(named)?
        }
        None => std::fs::read_to_string(&local).map_err(named)?,
    };
    let (text, gone) = without(&text, out)?;
    if let Some((remote, path)) = &device {
        remotefile::put(remote, path, text.as_bytes())?;
    }
    std::fs::write(&local, &text).map_err(named)?;
    Ok(gone.into_iter().map(|text| first_words(text)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(of: &[&str]) -> Vec<String> {
        of.iter().map(|text| (*text).to_owned()).collect()
    }

    #[test]
    fn a_shortened_file_loses_the_rest_and_the_gone_entry_is_reported() -> Result<(), String> {
        let out = texts(&["gone", "two"]);
        let (text, gone) = without("# kept\nprinciples = [\"one\", \"two\"]\n", &out)?;
        assert_eq!(text, "# kept\nprinciples = [\"one\"]\n");
        assert_eq!(gone, ["gone"]);
        Ok(())
    }

    #[test]
    fn a_duplicated_text_loses_one_entry_per_request_the_last_first() -> Result<(), String> {
        let file = "principles = [\"twin\", \"one\", \"twin\"]\n";
        let once = texts(&["twin"]);
        assert_eq!(without(file, &once)?.0, "principles = [\"twin\", \"one\"]\n");
        let thrice = texts(&["twin", "twin", "twin"]);
        let (text, gone) = without(file, &thrice)?;
        assert_eq!(text, "principles = [ \"one\"]\n");
        assert_eq!(gone, ["twin"]);
        Ok(())
    }

    #[test]
    fn an_unparsable_file_is_an_error() {
        for file in ["principles = [", "other = 1\n"] {
            let failed = without(file, &[]).err().unwrap_or_default();
            assert!(failed.starts_with(FILE), "{failed}");
        }
    }
}
