//! Validated relative paths and profile ids.

use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::de;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("path is empty")]
    Empty,
    #[error("path starts with `/`")]
    Absolute,
    #[error("path contains an empty component")]
    EmptyComponent,
    #[error("path contains a `.` or `..` component")]
    DotComponent,
    #[error("path contains a forbidden character {0:?}")]
    ForbiddenChar(char),
    #[error("profile id must be 1-64 characters of A-Z a-z 0-9 . _ -")]
    InvalidProfileId,
}

/// A relative path: `/`-separated, never empty, absolute or escaping upward.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(String);

impl RelPath {
    pub fn new(s: impl Into<String>) -> Result<Self, PathError> {
        let s = s.into();
        validate_rel(&s)?;
        Ok(Self(s))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }

    /// Component-wise prefix test: `a/b` starts with `a` but not with `a/b/c` or `a/bc`.
    pub fn starts_with(&self, base: &RelPath) -> bool {
        let mut mine = self.components();
        base.components().all(|b| mine.next() == Some(b))
    }

    pub fn to_path(&self, base: &Path) -> PathBuf {
        let mut out = base.to_path_buf();
        out.extend(self.components());
        out
    }
}

fn validate_rel(s: &str) -> Result<(), PathError> {
    if s.is_empty() {
        return Err(PathError::Empty);
    }
    if s.starts_with('/') {
        return Err(PathError::Absolute);
    }
    if let Some(c) = s.chars().find(|c| matches!(c, '\\' | ':' | '\0')) {
        return Err(PathError::ForbiddenChar(c));
    }
    for component in s.split('/') {
        match component {
            "" => return Err(PathError::EmptyComponent),
            "." | ".." => return Err(PathError::DotComponent),
            _ => {}
        }
    }
    Ok(())
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RelPath({:?})", self.0)
    }
}

impl FromStr for RelPath {
    type Err = PathError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl Serialize for RelPath {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for RelPath {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::new(s).map_err(de::Error::custom)
    }
}

/// A profile id: `[A-Za-z0-9._-]{1,64}`, not starting with `.`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProfileId(String);

impl ProfileId {
    pub fn new(s: impl Into<String>) -> Result<Self, PathError> {
        let s = s.into();
        let ok = (1..=64).contains(&s.len())
            && !s.starts_with('.')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if ok {
            Ok(Self(s))
        } else {
            Err(PathError::InvalidProfileId)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The ASCII-lowercased id: the key for comparing ids regardless of case.
    pub fn folded(&self) -> String {
        self.0.to_ascii_lowercase()
    }
}

impl fmt::Display for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for ProfileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ProfileId({:?})", self.0)
    }
}

impl FromStr for ProfileId {
    type Err = PathError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::new(s)
    }
}

impl Serialize for ProfileId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ProfileId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::new(s).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_path_accepts() {
        for s in [
            "a",
            "a/b",
            "mods/x.jar",
            "a b/c",
            ".hidden",
            "a/.b",
            "...",
            "..a",
            "файл/мод.jar",
            "a-b_c.d",
        ] {
            let p = RelPath::new(s).unwrap_or_else(|e| panic!("{s:?}: {e}"));
            assert_eq!(p.as_str(), s);
        }
    }

    #[test]
    fn rel_path_rejects() {
        let cases = [
            ("", PathError::Empty),
            ("/", PathError::Absolute),
            ("/a", PathError::Absolute),
            ("a/", PathError::EmptyComponent),
            ("a//b", PathError::EmptyComponent),
            (".", PathError::DotComponent),
            ("..", PathError::DotComponent),
            ("a/./b", PathError::DotComponent),
            ("a/..", PathError::DotComponent),
            ("../a", PathError::DotComponent),
            ("a\\b", PathError::ForbiddenChar('\\')),
            ("C:/a", PathError::ForbiddenChar(':')),
            ("a:b", PathError::ForbiddenChar(':')),
            ("a\0b", PathError::ForbiddenChar('\0')),
        ];
        for (s, want) in cases {
            assert_eq!(RelPath::new(s), Err(want), "input {s:?}");
        }
    }

    #[test]
    fn rel_path_components_and_prefix() {
        let p = RelPath::new("a/b/c").unwrap();
        assert_eq!(p.components().collect::<Vec<_>>(), ["a", "b", "c"]);
        let rel = |s: &str| RelPath::new(s).unwrap();
        assert!(p.starts_with(&rel("a")));
        assert!(p.starts_with(&rel("a/b")));
        assert!(p.starts_with(&rel("a/b/c")));
        assert!(!p.starts_with(&rel("a/b/c/d")));
        assert!(!p.starts_with(&rel("a/bc")));
        assert!(!rel("ab/c").starts_with(&rel("a")));
        assert!(!p.starts_with(&rel("b")));
    }

    #[test]
    fn rel_path_to_path() {
        let p = RelPath::new("mods/x.jar").unwrap();
        assert_eq!(
            p.to_path(Path::new("/data/c")),
            Path::new("/data/c").join("mods").join("x.jar")
        );
    }

    #[test]
    fn rel_path_serde() {
        let p = RelPath::new("a/b").unwrap();
        assert_eq!(serde_json::to_string(&p).unwrap(), "\"a/b\"");
        assert_eq!(serde_json::from_str::<RelPath>("\"a/b\"").unwrap(), p);
        assert!(serde_json::from_str::<RelPath>("\"../a\"").is_err());
        assert!(serde_json::from_str::<RelPath>("\"\"").is_err());
    }

    #[test]
    fn profile_id_table() {
        for ok in [
            "a",
            "main",
            "Survival-1.20.1",
            "a_b.c",
            "x".repeat(64).as_str(),
            "1",
        ] {
            assert_eq!(ProfileId::new(ok).unwrap().as_str(), ok);
        }
        for bad in [
            "",
            ".",
            "..",
            ".hidden",
            "a/b",
            "a b",
            "a\\b",
            "a:b",
            "é",
            "x".repeat(65).as_str(),
        ] {
            assert_eq!(
                ProfileId::new(bad),
                Err(PathError::InvalidProfileId),
                "input {bad:?}"
            );
        }
    }

    #[test]
    fn folded_lowercases_ascii() {
        assert_eq!(ProfileId::new("Main-1.20").unwrap().folded(), "main-1.20");
    }

    #[test]
    fn profile_id_serde() {
        let id: ProfileId = serde_json::from_str("\"main\"").unwrap();
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"main\"");
        assert!(serde_json::from_str::<ProfileId>("\"../x\"").is_err());
    }
}
