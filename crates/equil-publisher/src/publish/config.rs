//! The optional `<repo>/publisher.toml`: settings of the whole repository.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use equil_format::contacts::Contacts;
use serde::Deserialize;

use super::PublishError;

const CONFIG_FILE: &str = "publisher.toml";

/// Settings that apply to every profile of the repository.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PublisherConfig {
    /// Contact lines for players; they land in every profile manifest.
    #[serde(default)]
    pub contacts: Contacts,
}

/// Reads `<repo>/publisher.toml`; a missing file is the default config.
pub(crate) fn load(repo: &Path) -> Result<PublisherConfig, PublishError> {
    let path = repo.join(CONFIG_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(PublisherConfig::default()),
        Err(source) => return Err(PublishError::Io { path, source }),
    };
    toml::from_str(&text).map_err(|e| PublishError::Config {
        path,
        reason: e.to_string(),
    })
}
