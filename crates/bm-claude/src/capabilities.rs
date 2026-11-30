//! Capability check: which required capabilities are missing from the init list.

/// Required capabilities absent from `have`, in the order of `required`.
pub fn missing(required: &[String], have: &[String]) -> Vec<String> {
    required.iter().filter(|r| !have.contains(r)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::missing;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn all_present_none_one_two_missing() {
        let have = v(&["a", "b"]);
        assert!(missing(&v(&["a", "b"]), &have).is_empty());
        assert_eq!(missing(&v(&["a", "c"]), &have), v(&["c"]));
        assert_eq!(missing(&v(&["c", "a", "d"]), &have), v(&["c", "d"]));
    }
}
