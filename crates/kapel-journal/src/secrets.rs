//! Secrets never reach the journal (R-102): a value is replaced by a reference "secret:<name>".

use serde_json::Value;

/// Known secrets (name and value). Values are kept in memory only, never written anywhere.
#[derive(Default)]
pub struct Secrets(Vec<(String, String)>);

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secrets({} names)", self.0.len())
    }
}

impl Secrets {
    /// Empty values are ignored; longer values go first so a prefix cannot leave a tail.
    pub fn new<N: Into<String>, V: Into<String>>(pairs: impl IntoIterator<Item = (N, V)>) -> Self {
        let mut v: Vec<(String, String)> = pairs
            .into_iter()
            .map(|(n, s)| (n.into(), s.into()))
            .filter(|(_, s)| !s.is_empty())
            .collect();
        v.sort_by_key(|(_, s)| std::cmp::Reverse(s.len()));
        Self(v)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Replaces every occurrence of a secret value in a plain text.
    pub fn scrub_text(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for (name, value) in &self.0 {
            out = out.replace(value.as_str(), &format!("secret:{name}"));
        }
        out
    }

    /// Replaces every occurrence of a secret value in any string, object key included.
    pub fn scrub(&self, value: &mut Value) {
        match value {
            Value::String(s) => *s = self.scrub_text(s),
            Value::Array(items) => items.iter_mut().for_each(|v| self.scrub(v)),
            Value::Object(map) => {
                let old = std::mem::take(map);
                for (k, mut v) in old {
                    self.scrub(&mut v);
                    map.insert(self.scrub_text(&k), v);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_in_nested_values_keys_and_keeps_name() {
        let s = Secrets::new([("token", "abc123"), ("empty", "")]);
        let mut v = serde_json::json!({"a": ["x abc123 y"], "abc123": {"b": "abc123"}, "n": 5});
        s.scrub(&mut v);
        let text = v.to_string();
        assert!(!text.contains("abc123"));
        assert!(text.contains("secret:token") && text.contains("\"n\":5"));
    }

    #[test]
    fn plain_text_loses_every_value_longest_first() {
        let s = Secrets::new([("short", "abc"), ("long", "abcdef"), ("empty", "")]);
        assert_eq!(
            s.scrub_text("abcdef, abc, abc"),
            "secret:long, secret:short, secret:short"
        );
        assert_eq!(Secrets::default().scrub_text("abc"), "abc");
    }

    #[test]
    fn debug_does_not_show_values() {
        assert!(!format!("{:?}", Secrets::new([("t", "hunter2")])).contains("hunter2"));
    }
}
