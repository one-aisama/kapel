//! The Russian keyboard layout: its letters read as the Latin characters of the same keys (R-128).

use crate::text::t;

/// The Latin character on the key that types `c` in the Russian layout; any other character stays.
pub fn latin(c: char) -> char {
    t("keys.ru_row")
        .chars()
        .zip(t("keys.latin_row").chars())
        .find(|&(russian, _)| russian == c)
        .map_or(c, |(_, latin)| latin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Lang, set_lang};

    fn rows() -> (Vec<char>, Vec<char>) {
        let row = |key| t(key).chars().collect();
        (row("keys.ru_row"), row("keys.latin_row"))
    }

    #[test]
    fn the_letters_of_both_rows_map() {
        let (russian, keys) = rows();
        // 33 letters without Shift and 33 with it.
        assert_eq!((russian.len(), keys.len()), (66, 66));
        for (&from, &to) in russian.iter().zip(&keys) {
            assert_eq!(latin(from), to, "{from}");
        }
        let at = |i: usize| latin(russian[i]);
        assert_eq!([at(0), at(12), at(23), at(32)], ['q', 'a', 'z', '`']);
        assert_eq!([at(33), at(45), at(56), at(65)], ['Q', 'A', 'Z', '~']);
    }

    #[test]
    fn other_characters_stay() {
        for c in rows().1.into_iter().chain("0123456789/? -".chars()) {
            assert_eq!(latin(c), c);
        }
    }

    #[test]
    fn the_rows_are_the_same_in_both_languages() {
        let russian = rows();
        set_lang(Lang::En);
        assert_eq!(rows(), russian);
        set_lang(Lang::Ru);
    }
}
