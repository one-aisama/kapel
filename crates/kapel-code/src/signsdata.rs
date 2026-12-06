//! The signs of one language (tests, skips, checks, type widening) read from TOML text (R-146).

use serde::Deserialize;

/// How the tests of a language are found in its sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    RustAttributes,
    #[default]
    Lines,
}

/// The signs of one language; the engine names no language itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LanguageSigns {
    pub language: String,
    pub extensions: Vec<String>,
    #[serde(default)]
    pub method: Method,
    #[serde(default)]
    pub test_start: Vec<String>,
    #[serde(default)]
    pub skip: Vec<String>,
    #[serde(default)]
    pub checks: Vec<String>,
    #[serde(default)]
    pub type_widening: Vec<String>,
}

/// Why a text of signs was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignsError {
    Toml(String),
    BlankLanguage,
    NoExtension,
    BlankPattern(&'static str),
    MissingForLines(&'static str),
}

impl std::fmt::Display for SignsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Toml(e) => write!(f, "signs text is not valid: {e}"),
            Self::BlankLanguage => write!(f, "language is blank"),
            Self::NoExtension => write!(f, "no extension"),
            Self::BlankPattern(list) => write!(f, "blank pattern in {list}"),
            Self::MissingForLines(list) => write!(f, "method lines needs a non-empty {list}"),
        }
    }
}

impl std::error::Error for SignsError {}

/// Reads and checks the signs of one language.
pub fn parse_signs(text: &str) -> Result<LanguageSigns, SignsError> {
    let signs: LanguageSigns = toml::from_str(text).map_err(|e| SignsError::Toml(e.to_string()))?;
    if signs.language.trim().is_empty() {
        return Err(SignsError::BlankLanguage);
    }
    if signs.extensions.is_empty() {
        return Err(SignsError::NoExtension);
    }
    let lists = [
        ("extensions", &signs.extensions),
        ("test_start", &signs.test_start),
        ("skip", &signs.skip),
        ("checks", &signs.checks),
        ("type_widening", &signs.type_widening),
    ];
    for (name, list) in lists {
        if list.iter().any(|p| p.trim().is_empty()) {
            return Err(SignsError::BlankPattern(name));
        }
    }
    if signs.method == Method::Lines {
        if signs.test_start.is_empty() {
            return Err(SignsError::MissingForLines("test_start"));
        }
        if signs.checks.is_empty() {
            return Err(SignsError::MissingForLines("checks"));
        }
    }
    Ok(signs)
}

impl LanguageSigns {
    /// False when the language has no type signs ("types not checked").
    pub fn types_checked(&self) -> bool {
        !self.type_widening.is_empty()
    }
}

/// The signs whose extensions hold `ext`.
pub fn for_extension<'a>(all: &'a [LanguageSigns], ext: &str) -> Option<&'a LanguageSigns> {
    all.iter().find(|s| s.extensions.iter().any(|e| e == ext))
}

/// The signs of Rust, used until the system gives signs.
pub fn builtin_rust() -> LanguageSigns {
    LanguageSigns {
        language: "rust".into(),
        extensions: vec!["rs".into()],
        method: Method::RustAttributes,
        test_start: Vec::new(),
        skip: Vec::new(),
        checks: Vec::new(),
        type_widening: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: &str = "language = \"python\"\nextensions = [\"py\"]\nmethod = \"lines\"\n\
        test_start = [\"def test_\"]\nskip = [\"@pytest.mark.skip\"]\nchecks = [\"assert \"]\n\
        type_widening = [\"Any\"]\n";

    #[test]
    fn full_text_parses() {
        let s = parse_signs(FULL).unwrap();
        assert_eq!(s.language, "python");
        assert_eq!(s.method, Method::Lines);
        assert_eq!(s.skip, ["@pytest.mark.skip"]);
        assert!(s.types_checked());
        let rust = "language = \"rust\"\nextensions = [\"rs\"]\nmethod = \"rust_attributes\"\n";
        assert_eq!(parse_signs(rust).unwrap().method, Method::RustAttributes);
    }

    #[test]
    fn refusals() {
        let blank = FULL.replace("python", " ");
        assert_eq!(parse_signs(&blank), Err(SignsError::BlankLanguage));
        let none = FULL.replace("[\"py\"]", "[]");
        assert_eq!(parse_signs(&none), Err(SignsError::NoExtension));
        let pat = FULL.replace("\"Any\"", "\" \"");
        assert_eq!(parse_signs(&pat), Err(SignsError::BlankPattern("type_widening")));
        let start = FULL.replace("[\"def test_\"]", "[]");
        assert_eq!(parse_signs(&start), Err(SignsError::MissingForLines("test_start")));
        let checks = FULL.replace("[\"assert \"]", "[]");
        assert_eq!(parse_signs(&checks), Err(SignsError::MissingForLines("checks")));
        assert!(matches!(parse_signs("language = ["), Err(SignsError::Toml(_))));
        let typo = format!("{FULL}skips = [\"x\"]\n");
        assert!(matches!(parse_signs(&typo), Err(SignsError::Toml(_))));
    }

    #[test]
    fn extension_lookup_and_types() {
        let py = parse_signs(FULL).unwrap();
        let plain = parse_signs(&FULL.replace("\"Any\"", "").replace("[\"py\"]", "[\"js\"]"));
        let js = plain.unwrap();
        assert!(!js.types_checked());
        let all = [py, js];
        assert_eq!(for_extension(&all, "js").map(|s| s.extensions[0].as_str()), Some("js"));
        assert!(for_extension(&all, "go").is_none());
    }
}
