//! The declaration of a norm that a system applies, read from TOML text (R-143).

use std::collections::BTreeSet;

use serde::Deserialize;

use crate::class::is_blank_text;

/// A declared norm.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Norm {
    pub name: String,
    pub version: String,
    /// Name of the setting that holds the chosen level.
    pub level: Option<String>,
    #[serde(default)]
    pub clauses: Vec<Clause>,
}

/// One clause of a norm.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clause {
    pub id: String,
    pub title: String,
    /// Ids of the elements that hold the clause.
    #[serde(default)]
    pub elements: Vec<String>,
    /// Lowest level that asks for the clause.
    pub min_level: Option<u32>,
}

/// Why a norm declaration is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NormError {
    /// Not TOML of the declared shape; carries the parser's message.
    Syntax(String),
    BlankName,
    BlankVersion,
    BlankClauseId,
    /// Carries the id of the clause.
    BlankClauseTitle(String),
    DuplicateClause(String),
}

/// Reads a norm; refuses unknown keys, a blank name, version, clause id or clause title and a clause id
/// repeated up to surrounding spaces.
pub fn parse_norm(text: &str) -> Result<Norm, NormError> {
    let norm: Norm = toml::from_str(text).map_err(|e| NormError::Syntax(e.to_string()))?;
    if is_blank_text(&norm.name) {
        return Err(NormError::BlankName);
    }
    if is_blank_text(&norm.version) {
        return Err(NormError::BlankVersion);
    }
    let mut ids = BTreeSet::new();
    for clause in &norm.clauses {
        if is_blank_text(&clause.id) {
            return Err(NormError::BlankClauseId);
        }
        if is_blank_text(&clause.title) {
            return Err(NormError::BlankClauseTitle(clause.id.clone()));
        }
        if !ids.insert(clause.id.trim()) {
            return Err(NormError::DuplicateClause(clause.id.clone()));
        }
    }
    Ok(norm)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "name = \"n\"\nversion = \"1\"\n";

    fn clause(id: &str) -> String {
        format!("[[clauses]]\nid = \"{id}\"\ntitle = \"t\"\n")
    }

    #[test]
    fn full_declaration_is_read() {
        let text = format!(
            "{HEAD}level = \"norm.level\"\n{}elements = [\"a\", \"b\"]\nmin_level = 2\n{}",
            clause("c1"),
            clause("c2")
        );
        let held = Clause {
            id: "c1".into(),
            title: "t".into(),
            elements: vec!["a".into(), "b".into()],
            min_level: Some(2),
        };
        let bare = Clause {
            id: "c2".into(),
            title: "t".into(),
            elements: vec![],
            min_level: None,
        };
        let norm = Norm {
            name: "n".into(),
            version: "1".into(),
            level: Some("norm.level".into()),
            clauses: vec![held, bare],
        };
        assert_eq!(parse_norm(&text), Ok(norm));
        assert!(parse_norm(HEAD).is_ok_and(|n| n.level.is_none() && n.clauses.is_empty()));
    }

    #[test]
    fn unknown_keys_are_refused() {
        for text in [
            format!("{HEAD}extra = 1\n"),
            format!("{HEAD}{}extra = 1\n", clause("c")),
        ] {
            assert!(matches!(parse_norm(&text), Err(NormError::Syntax(m)) if m.contains("extra")));
        }
    }

    #[test]
    fn blank_and_repeated_are_refused() {
        let blank_name = "name = \" \"\nversion = \"1\"\n";
        assert_eq!(parse_norm(blank_name), Err(NormError::BlankName));
        let blank_version = "name = \"n\"\nversion = \"\"\n";
        assert_eq!(parse_norm(blank_version), Err(NormError::BlankVersion));
        let blank_id = format!("{HEAD}{}", clause(" "));
        assert_eq!(parse_norm(&blank_id), Err(NormError::BlankClauseId));
        let twice = format!("{HEAD}{}{}", clause("c"), clause("c"));
        assert_eq!(parse_norm(&twice), Err(NormError::DuplicateClause("c".into())));
        let spaced = format!("{HEAD}{}{}", clause("c"), clause(" c "));
        assert_eq!(parse_norm(&spaced), Err(NormError::DuplicateClause(" c ".into())));
        for title in ["", " "] {
            let untitled = format!("{HEAD}[[clauses]]\nid = \"c\"\ntitle = \"{title}\"\n");
            let refused = Err(NormError::BlankClauseTitle("c".into()));
            assert_eq!(parse_norm(&untitled), refused);
        }
    }
}
