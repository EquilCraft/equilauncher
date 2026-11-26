//! Plain types shared by the flow and the window.

/// The language of the prestarter's own texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

impl Lang {
    /// `en` or `ru`; anything else is `None`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "en" => Some(Self::En),
            "ru" => Some(Self::Ru),
            _ => None,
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
    fn lang_parses_the_two_codes_only() {
        assert_eq!(Lang::parse("en"), Some(Lang::En));
        assert_eq!(Lang::parse("ru"), Some(Lang::Ru));
        for bad in ["", "EN", "de", "en "] {
            assert_eq!(Lang::parse(bad), None, "{bad:?}");
        }
    }
}
