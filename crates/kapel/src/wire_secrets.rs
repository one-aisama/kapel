//! Finds the secret values of the environment that the journal must never hold (R-102).

use std::path::Path;

const MARKS: [&str; 10] = [
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "API_KEY",
    "APIKEY",
    "ACCESS_KEY",
    "PRIVATE_KEY",
    "CREDENTIAL",
    "COOKIE",
];

/// The (name, value) pairs to scrub: variables named like secrets and those the config lists in `secret_env`.
pub fn secrets(
    env: impl IntoIterator<Item = (String, String)>,
    config_text: &str,
) -> Result<Vec<(String, String)>, String> {
    let config: toml::Table = config_text
        .parse()
        .map_err(|_| "the local config is not valid TOML".to_string())?;
    let listed: Vec<&str> = match config.get("secret_env") {
        None => Vec::new(),
        Some(toml::Value::Array(names)) => names
            .iter()
            .map(|n| n.as_str().ok_or("secret_env must be a list of names"))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err("secret_env must be a list of names".into()),
    };
    Ok(env
        .into_iter()
        .filter(|(name, value)| {
            let upper = name.to_uppercase();
            let auto =
                MARKS.iter().any(|m| upper.contains(m)) && value.chars().count() >= 8 && !Path::new(value).exists();
            auto || (listed.contains(&name.as_str()) && !value.is_empty())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::secrets;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn names_length_and_paths_decide() {
        let env = pairs(&[
            ("my_api_key", "abcdefgh"),
            ("GH_TOKEN", "short"),
            ("PLAIN", "abcdefghij"),
            ("KEY_PASSWORD", env!("CARGO_MANIFEST_DIR")),
            ("GONE_PASSWORD", "/no/such/path/here"),
        ]);
        let want = pairs(&[("my_api_key", "abcdefgh"), ("GONE_PASSWORD", "/no/such/path/here")]);
        assert_eq!(secrets(env, ""), Ok(want));
    }

    #[test]
    fn the_config_lists_more_names_of_any_length() {
        let env = pairs(&[("MINE", "x"), ("EMPTY", ""), ("OTHER", "y")]);
        let got = secrets(env, "other = 1\nsecret_env = [\"MINE\", \"EMPTY\"]");
        assert_eq!(got, Ok(pairs(&[("MINE", "x")])));
    }

    #[test]
    fn a_wrong_type_is_an_error_naming_the_key_only() {
        for text in ["secret_env = \"TOKEN\"", "secret_env = [1]"] {
            assert_eq!(secrets([], text), Err("secret_env must be a list of names".to_string()));
        }
    }
}
