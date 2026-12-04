//! Visible texts of the interface, read from `locales/tui/<area>.<lang>.toml`.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Language of the interface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Ru,
    En,
}

thread_local! {
    static CURRENT: Cell<Lang> = const { Cell::new(Lang::Ru) };
}

/// Sets the language of the current thread.
pub fn set_lang(lang: Lang) {
    CURRENT.set(lang);
}

/// The language of the current thread.
pub fn lang() -> Lang {
    CURRENT.get()
}

macro_rules! areas {
    ($($area:literal),*) => {
        /// Every area with its Russian and English files.
        const AREAS: &[(&str, &str, &str)] = &[$((
            $area,
            include_str!(concat!("../../../locales/tui/", $area, ".ru.toml")),
            include_str!(concat!("../../../locales/tui/", $area, ".en.toml")),
        )),*];
    };
}

areas!(
    "common",
    "shell",
    "work",
    "notices",
    "sessions",
    "projects",
    "card",
    "newproject",
    "processes",
    "connect",
    "systems",
    "settings",
    "keys"
);

/// A file: a text or a list of words under each key.
type Texts = toml::Table;

/// Parsed files by area: Russian, then English. A broken file gives no texts; the tests reject it.
static TABLES: LazyLock<BTreeMap<&str, [Texts; 2]>> = LazyLock::new(|| {
    let parse = |file| toml::from_str::<Texts>(file).unwrap_or_default();
    AREAS
        .iter()
        .map(|&(area, ru, en)| (area, [parse(ru), parse(en)]))
        .collect()
});

/// The text of the key `area.name` in the current language; an unknown key returns itself.
pub fn t(key: &str) -> String {
    value(key).and_then(toml::Value::as_str).unwrap_or(key).to_owned()
}

/// The words of the list `area.name` in the current language; an unknown key gives none.
pub fn list(key: &str) -> Vec<String> {
    let words = value(key).and_then(toml::Value::as_array).into_iter().flatten();
    words.filter_map(toml::Value::as_str).map(str::to_owned).collect()
}

/// What the file of the area holds under the name in the current language.
fn value(key: &str) -> Option<&'static toml::Value> {
    let (area, name) = key.split_once('.')?;
    TABLES.get(area)?[CURRENT.get() as usize].get(name)
}

/// The text of `key` with every `{name}` placeholder replaced by its value.
pub fn fill(key: &str, values: &[(&str, &str)]) -> String {
    replace_placeholders(&t(key), values)
}

/// One pass over the template, so braces inside a value stay as they are.
fn replace_placeholders(template: &str, values: &[(&str, &str)]) -> String {
    let mut parts = template.split('{');
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let found = part.split_once('}').and_then(|(name, rest)| {
            let (_, value) = values.iter().find(|(n, _)| *n == name)?;
            Some((value, rest))
        });
        match found {
            Some((value, rest)) => out.extend([*value, rest]),
            None => out.extend(["{", part]),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_area_has_the_same_keys_in_both_languages() {
        for (area, ru, en) in AREAS {
            let keys = |file: &str| {
                let texts: Texts = toml::from_str(file).expect(area);
                let word_list = |v: &toml::Value| v.as_array().is_some_and(|a| a.iter().all(toml::Value::is_str));
                assert!(texts.values().all(|v| v.is_str() || word_list(v)), "{area}");
                texts.keys().cloned().collect::<Vec<_>>()
            };
            assert_eq!(keys(ru), keys(en), "{area}");
        }
    }

    #[test]
    fn an_unknown_key_returns_itself() {
        for key in ["common.no_such_text", "nowhere.too_small", "plain"] {
            assert_eq!(t(key), key);
        }
    }

    #[test]
    fn placeholders_are_filled() {
        let values = [("name", "{count}"), ("count", "2")];
        assert_eq!(
            replace_placeholders("{name}: {count}/{count} {other} {", &values),
            "{count}: 2/2 {other} {"
        );
        // An unknown key is its own template.
        assert_eq!(fill("on {count}", &values), "on 2");
    }

    #[test]
    fn the_language_switch_changes_the_text() {
        let russian = t("common.too_small");
        set_lang(Lang::En);
        let english = t("common.too_small");
        assert_ne!(russian, english);
        assert_ne!(english, "common.too_small");
        set_lang(Lang::Ru);
        assert_eq!(t("common.too_small"), russian);
    }
}
