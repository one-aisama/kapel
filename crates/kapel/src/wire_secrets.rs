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

/// The (name, value) pairs to scrub: variables named like secrets and those the config lists in `secret_env` or names in a `[[project_key]]` `env`.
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
    let key_envs: Vec<&str> = match config.get("project_key") {
        Some(toml::Value::Array(entries)) => entries
            .iter()
            .filter_map(|e| e.get("env").and_then(toml::Value::as_str))
            .collect(),
        _ => Vec::new(),
    };
    Ok(env
        .into_iter()
        .filter(|(name, value)| {
            let upper = name.to_uppercase();
            let auto =
                MARKS.iter().any(|m| upper.contains(m)) && value.chars().count() >= 8 && !Path::new(value).exists();
            let named = listed.contains(&name.as_str()) || key_envs.contains(&name.as_str());
            auto || (named && !value.is_empty())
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
    fn project_key_variables_are_scrubbed_whatever_their_name() {
        let env = pairs(&[("CORE_A", "x"), ("CORE_B", ""), ("OTHER", "y")]);
        let config = "[[project_key]]\nproject = \"a\"\nname = \"K\"\nenv = \"CORE_A\"\n\n[[project_key]]\nproject = \"a\"\nname = \"L\"\nenv = \"CORE_B\"\n";
        assert_eq!(secrets(env, config), Ok(pairs(&[("CORE_A", "x")])));
    }

    #[test]
    fn a_wrong_type_is_an_error_naming_the_key_only() {
        for text in ["secret_env = \"TOKEN\"", "secret_env = [1]"] {
            assert_eq!(secrets([], text), Err("secret_env must be a list of names".to_string()));
        }
    }
}
