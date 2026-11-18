//! The compiled-in configuration of one launcher build.

use equil_format::sign::PublicKey;
use url::Url;

/// Everything the core knows before it talks to the backend.
#[derive(Debug, Clone)]
pub struct CoreConfig {
    pub project_name: String,
    /// The one compiled-in URL; every other URL comes from the backend.
    pub backend_url: Url,
    /// Trusted Ed25519 keys for manifests and references.
    pub public_keys: Vec<PublicKey>,
    pub max_accounts: usize,
    pub parallel_downloads: usize,
}

impl CoreConfig {
    pub const DEFAULT_MAX_ACCOUNTS: usize = 3;
    pub const DEFAULT_PARALLEL_DOWNLOADS: usize = 10;

    pub fn new(project_name: String, backend_url: Url, public_keys: Vec<PublicKey>) -> Self {
        Self {
            project_name,
            backend_url,
            public_keys,
            max_accounts: Self::DEFAULT_MAX_ACCOUNTS,
            parallel_downloads: Self::DEFAULT_PARALLEL_DOWNLOADS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults() {
        let url = Url::parse("http://127.0.0.1:1/").unwrap();
        let config = CoreConfig::new("demo".to_owned(), url.clone(), Vec::new());
        assert_eq!(config.project_name, "demo");
        assert_eq!(config.backend_url, url);
        assert_eq!((config.max_accounts, config.parallel_downloads), (3, 10));
    }
}
