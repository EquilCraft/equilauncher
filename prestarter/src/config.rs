//! The compiled-in project configuration.

use equil_format::sign::{PublicKey, SignError};
use reqwest::Url;

use crate::model::Lang;

const DEFAULT_PROJECT_NAME: &str = "equilauncher";
const DEFAULT_BACKEND_URL: &str = "http://127.0.0.1:8080/";

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("EQUIL_BACKEND_URL is not a valid URL: {0}")]
    BackendUrl(String),
    #[error("EQUIL_PUBLIC_KEYS holds an invalid key: {0}")]
    PublicKey(#[from] SignError),
    #[error("EQUIL_LANGUAGE must be `en` or `ru`, got {0:?}")]
    Language(String),
}

/// What the build of this project fixed at compile time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub project_name: String,
    /// The one URL the prestarter knows; every other URL comes from the backend.
    pub backend_url: Url,
    pub public_keys: Vec<PublicKey>,
    pub lang: Lang,
}

impl Config {
    /// Reads the values the build was given through the environment.
    pub fn compiled() -> Result<Self, ConfigError> {
        Self::parse(
            option_env!("EQUIL_PROJECT_NAME"),
            option_env!("EQUIL_BACKEND_URL"),
            option_env!("EQUIL_PUBLIC_KEYS"),
            option_env!("EQUIL_LANGUAGE"),
        )
    }

    /// `public_keys` is a comma-separated list of base64 keys. A missing
    /// value takes its default: no keys, `en`.
    pub fn parse(
        project_name: Option<&str>,
        backend_url: Option<&str>,
        public_keys: Option<&str>,
        lang: Option<&str>,
    ) -> Result<Self, ConfigError> {
        let backend_url = backend_url.unwrap_or(DEFAULT_BACKEND_URL);
        let backend_url =
            Url::parse(backend_url).map_err(|e| ConfigError::BackendUrl(e.to_string()))?;
        let public_keys = public_keys
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::parse)
            .collect::<Result<Vec<PublicKey>, _>>()?;
        let lang = match lang {
            None => Lang::En,
            Some(s) => Lang::parse(s).ok_or_else(|| ConfigError::Language(s.to_owned()))?,
        };
        Ok(Self {
            project_name: project_name.unwrap_or(DEFAULT_PROJECT_NAME).to_owned(),
            backend_url,
            public_keys,
            lang,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    #[test]
    fn defaults() {
        let c = Config::parse(None, None, None, None).unwrap();
        assert_eq!(c.project_name, "equilauncher");
        assert_eq!(c.backend_url.as_str(), "http://127.0.0.1:8080/");
        assert!(c.public_keys.is_empty());
        assert_eq!(c.lang, Lang::En);
    }

    #[test]
    fn explicit_values() {
        let a = test_support::key().public_key();
        let b = test_support::other_key().public_key();
        let keys = format!("{a}, {b},");
        let c = Config::parse(
            Some("demo"),
            Some("https://api.example.org/base"),
            Some(&keys),
            Some("ru"),
        )
        .unwrap();
        assert_eq!(c.project_name, "demo");
        assert_eq!(c.backend_url.as_str(), "https://api.example.org/base");
        assert_eq!(c.public_keys, vec![a, b]);
        assert_eq!(c.lang, Lang::Ru);
    }

    #[test]
    fn empty_key_list_is_no_keys() {
        let c = Config::parse(None, None, Some(""), None).unwrap();
        assert!(c.public_keys.is_empty());
    }

    #[test]
    fn bad_values_are_errors() {
        assert!(matches!(
            Config::parse(None, Some("not a url"), None, None),
            Err(ConfigError::BackendUrl(_))
        ));
        assert!(matches!(
            Config::parse(None, None, Some("AAAA"), None),
            Err(ConfigError::PublicKey(_))
        ));
        let good = test_support::key().public_key().to_string();
        let mixed = format!("{good},nope");
        assert!(matches!(
            Config::parse(None, None, Some(&mixed), None),
            Err(ConfigError::PublicKey(_))
        ));
        assert!(matches!(
            Config::parse(None, None, None, Some("de")),
            Err(ConfigError::Language(_))
        ));
    }

    #[test]
    fn compiled_defaults_build_in_tests() {
        // The test build sets none of the variables.
        if option_env!("EQUIL_BACKEND_URL").is_none() {
            assert!(Config::compiled().is_ok());
        }
    }
}
