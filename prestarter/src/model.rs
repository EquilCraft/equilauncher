//! Plain types shared by the flow and the window.

use equil_format::project::Language;

/// The language of the prestarter's own texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

impl From<Language> for Lang {
    fn from(language: Language) -> Self {
        match language {
            Language::En => Self::En,
            Language::Ru => Self::Ru,
        }
    }
}

/// Download progress for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Progress {
    pub done: u64,
    pub total: u64,
    pub bytes_per_sec: u64,
}

/// Why the install failed, for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// The download did not match the signed release.
    Damaged,
    /// The backend or the storage could not be reached.
    Unavailable,
}

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Progress(Progress),
    Failed(Failure),
}

/// The player's answer on the failure screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Retry,
    Close,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_follows_the_project_language() {
        assert_eq!(Lang::from(Language::En), Lang::En);
        assert_eq!(Lang::from(Language::Ru), Lang::Ru);
    }
}
