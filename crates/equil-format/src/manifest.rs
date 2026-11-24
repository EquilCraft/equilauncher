//! The signed per-profile manifest: launch description, file list, groups.

use serde::de;
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::contacts::Contacts;
use crate::hash::Blake3Hash;
use crate::paths::{ProfileId, RelPath};
use crate::platform::{Arch, Os, Platform, PlatformFilter};
use crate::{FORMAT_VERSION, FormatError, encode_json, is_false, parse_json};

/// A content-addressed object: its BLAKE3 and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectRef {
    pub hash: Blake3Hash,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetsRef {
    pub index_id: String,
    /// The published `AssetList` object.
    pub list: ObjectRef,
}

/// A Java runtime. `dir` is relative to the client repository root;
/// `executable` is relative to the runtime directory.
///
/// In [`Launch::java`] `dir` is the edition (`runtimes/graalvm-25`), the
/// runtime of one platform lives in [`runtime_dir`] of it. In
/// [`ResolvedLaunch::java`] `dir` is already that runtime directory, the same
/// as in the manifest's Java `FileEntry` paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JavaRef {
    pub dir: RelPath,
    pub executable: RelPath,
}

/// The Java override of a platform section: only another edition. The
/// executable stays the top-level one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformJava {
    pub dir: RelPath,
}

/// The directory of `edition` for `platform`: the platform is appended to the
/// last component (`runtimes/graalvm-25` -> `runtimes/graalvm-25-linux-x86_64`).
pub fn runtime_dir(edition: &RelPath, platform: Platform) -> RelPath {
    // The suffix adds only characters that are valid in any component.
    #[allow(clippy::expect_used)]
    RelPath::new(format!("{edition}-{platform}")).expect("an edition with a suffix is a valid path")
}

/// Which folders of the client directory an alt copy links instead of copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Linked {
    /// The whole client directory (`["*"]`).
    All,
    Dirs(Vec<RelPath>),
}

impl Default for Linked {
    /// `["config"]`.
    fn default() -> Self {
        // "config" is a valid RelPath; a test pins this.
        #[allow(clippy::expect_used)]
        let config = RelPath::new("config").expect("`config` is a valid relative path");
        Linked::Dirs(vec![config])
    }
}

impl Serialize for Linked {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Linked::All => {
                let mut seq = serializer.serialize_seq(Some(1))?;
                seq.serialize_element("*")?;
                seq.end()
            }
            Linked::Dirs(dirs) => dirs.serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Linked {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let items = Vec::<String>::deserialize(deserializer)?;
        if items.iter().any(|s| s == "*") {
            return if items.len() == 1 {
                Ok(Linked::All)
            } else {
                Err(de::Error::custom(
                    "`*` cannot be combined with other entries",
                ))
            };
        }
        items
            .into_iter()
            .map(|s| RelPath::new(s).map_err(de::Error::custom))
            .collect::<Result<_, _>>()
            .map(Linked::Dirs)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModGroup {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Enabled by default.
    #[serde(default, skip_serializing_if = "is_false")]
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileRoot {
    /// Relative to the client directory.
    Client,
    /// A file of a platform's Java runtime directory; paths are
    /// repo-relative and every entry carries the platform filter of its
    /// runtime directory.
    Java,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Strict,
    Once,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub root: FileRoot,
    pub path: RelPath,
    pub hash: Blake3Hash,
    pub size: u64,
    pub category: Category,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<PlatformFilter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub executable: bool,
}

impl FileEntry {
    /// An empty `platforms` list means every platform.
    pub fn applies_to(&self, platform: Platform) -> bool {
        self.platforms.is_empty() || self.platforms.iter().any(|f| f.matches(platform))
    }
}

/// A per-OS/arch section of the launch description.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformLaunch {
    pub os: Os,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<Arch>,
    /// Another edition for this platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java: Option<PlatformJava>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub natives_dir: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classpath: Vec<RelPath>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module_path: Vec<RelPath>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jvm_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub game_args: Vec<String>,
}

impl PlatformLaunch {
    pub fn filter(&self) -> PlatformFilter {
        PlatformFilter {
            os: self.os,
            arch: self.arch,
        }
    }
}

/// Everything needed to build the command line, before placeholders are
/// substituted. Paths are relative to the client directory, except
/// `java.dir`, the repo-relative Java edition (see [`JavaRef`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launch {
    pub main_class: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub classpath: Vec<RelPath>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub module_path: Vec<RelPath>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jvm_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub game_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub natives_dir: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<RelPath>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_jvm_arg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java: Option<JavaRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<PlatformLaunch>,
}

/// A [`Launch`] with the matching platform sections folded in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLaunch {
    pub main_class: String,
    pub classpath: Vec<RelPath>,
    pub module_path: Vec<RelPath>,
    pub jvm_args: Vec<String>,
    pub game_args: Vec<String>,
    pub natives_dir: Option<RelPath>,
    pub working_dir: Option<RelPath>,
    pub auth_jvm_arg: Option<String>,
    pub java: Option<JavaRef>,
}

impl Launch {
    /// Applies the sections that match `platform`, in order: `java` and
    /// `natives_dir` override, the lists are appended. The resulting `java` is
    /// the runtime directory of `platform` (see [`runtime_dir`]); it is `None`
    /// when the launch has no top-level `java`.
    pub fn for_platform(&self, platform: Platform) -> ResolvedLaunch {
        let mut out = ResolvedLaunch {
            main_class: self.main_class.clone(),
            classpath: self.classpath.clone(),
            module_path: self.module_path.clone(),
            jvm_args: self.jvm_args.clone(),
            game_args: self.game_args.clone(),
            natives_dir: self.natives_dir.clone(),
            working_dir: self.working_dir.clone(),
            auth_jvm_arg: self.auth_jvm_arg.clone(),
            java: None,
        };
        let mut edition = self.java.as_ref().map(|j| &j.dir);
        for section in self
            .platforms
            .iter()
            .filter(|s| s.filter().matches(platform))
        {
            if let Some(java) = &section.java {
                edition = Some(&java.dir);
            }
            if let Some(dir) = &section.natives_dir {
                out.natives_dir = Some(dir.clone());
            }
            out.classpath.extend_from_slice(&section.classpath);
            out.module_path.extend_from_slice(&section.module_path);
            out.jvm_args.extend_from_slice(&section.jvm_args);
            out.game_args.extend_from_slice(&section.game_args);
        }
        out.java = self
            .java
            .as_ref()
            .zip(edition)
            .map(|(top, edition)| JavaRef {
                dir: runtime_dir(edition, platform),
                executable: top.executable.clone(),
            });
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub profile: ProfileId,
    /// Rollback protection: the launcher rejects a value below the highest it saw.
    pub sequence: u64,
    /// The Minecraft version of the profile, copied from `profile.toml`.
    /// Display data: no launcher code reads or branches on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minecraft_version: Option<String>,
    pub launch: Launch,
    /// Admin-listed strict paths (the Java directory is always strict).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strict: Vec<RelPath>,
    #[serde(default)]
    pub linked: Linked,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mod_groups: Vec<ModGroup>,
    /// Admin contact lines, shown when the profile cannot start.
    #[serde(default, skip_serializing_if = "Contacts::is_empty")]
    pub contacts: Contacts,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<AssetsRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileEntry>,
}

impl Manifest {
    pub fn new(profile: ProfileId, sequence: u64, launch: Launch) -> Self {
        Self {
            format: FORMAT_VERSION,
            profile,
            sequence,
            minecraft_version: None,
            launch,
            strict: Vec::new(),
            linked: Linked::default(),
            mod_groups: Vec::new(),
            contacts: Contacts::default(),
            assets: None,
            files: Vec::new(),
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, FormatError> {
        parse_json(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        encode_json(self)
    }

    /// The Java runtime of `platform`, when the manifest has one: the launch
    /// resolves to a runtime directory and a Java file that applies to
    /// `platform` lies under it. Presence only: the executable is not checked
    /// (on Windows `bin/java` resolves to `bin/java.exe`).
    pub fn java_for(&self, platform: Platform) -> Option<JavaRef> {
        let java = self.launch.for_platform(platform).java?;
        self.files
            .iter()
            .any(|f| {
                f.root == FileRoot::Java && f.applies_to(platform) && f.path.starts_with(&java.dir)
            })
            .then_some(java)
    }
}
