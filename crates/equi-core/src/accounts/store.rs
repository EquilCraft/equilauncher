//! `accounts.json`: the known accounts, in insertion order. Tokens are not
//! here, they live in the secret store.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use super::AccountsError;
use crate::atomic::write_atomic;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountInfo {
    pub uuid: Uuid,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_url: Option<Url>,
}

#[derive(Default, Serialize, Deserialize)]
struct AccountsFile {
    accounts: Vec<AccountInfo>,
}

/// A missing file is an empty list.
pub(super) fn load(path: &Path) -> Result<Vec<AccountInfo>, AccountsError> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<AccountsFile>(&bytes)
            .map(|file| file.accounts)
            .map_err(|e| AccountsError::Corrupt(e.to_string())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn save(path: &Path, accounts: &[AccountInfo]) -> Result<(), AccountsError> {
    let file = AccountsFile {
        accounts: accounts.to_vec(),
    };
    let bytes =
        serde_json::to_vec_pretty(&file).map_err(|e| AccountsError::Corrupt(e.to_string()))?;
    Ok(write_atomic(path, &bytes, false)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str) -> AccountInfo {
        AccountInfo {
            uuid: Uuid::new_v4(),
            username: name.to_owned(),
            skin_url: None,
        }
    }

    #[test]
    fn missing_file_is_empty_and_order_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        assert!(load(&path).unwrap().is_empty());

        let accounts = vec![info("b"), info("a"), info("c")];
        save(&path, &accounts).unwrap();
        assert_eq!(load(&path).unwrap(), accounts);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"accounts\""));
    }

    #[test]
    fn a_corrupt_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("accounts.json");
        fs::write(&path, "[]").unwrap();
        assert!(matches!(load(&path), Err(AccountsError::Corrupt(_))));
    }
}
