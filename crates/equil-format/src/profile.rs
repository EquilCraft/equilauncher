//! The admin-written `profile.toml` in the client repository.

use serde::{Deserialize, Deserializer, Serialize};

use crate::FormatError;
use crate::manifest::{JavaRef, Launch, Linked, PlatformJava, PlatformLaunch};
use crate::paths::RelPath;
use crate::platform::{Arch, Os};

/// `deny_unknown_fields` twin of [`JavaRef`], so a typo in the profile fails.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JavaDef {
    dir: RelPath,
    executable: RelPath,
}

fn java_def<'de, D: Deserializer<'de>>(d: D) -> Result<Option<JavaRef>, D::Error> {
    Ok(Option::<JavaDef>::deserialize(d)?.map(|j| JavaRef {
        dir: j.dir,
        executable: j.executable,
    }))
}

/// `deny_unknown_fields` twin of [`PlatformJava`]: a section may only name
/// another edition, never another executable.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlatformJavaDef {
    dir: RelPath,
}

fn platform_java_def<'de, D: Deserializer<'de>>(d: D) -> Result<Option<PlatformJava>, D::Error> {
    Ok(Option::<PlatformJavaDef>::deserialize(d)?.map(|j| PlatformJava { dir: j.dir }))
}

/// An optional mod group. `files` are relative to the client directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileModGroup {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub files: Vec<RelPath>,
}

/// A per-OS/arch section. `files` are client-directory paths that belong to
/// this platform only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilePlatform {
    pub os: Os,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<Arch>,
    #[serde(
        default,
        deserialize_with = "platform_java_def",
        skip_serializing_if = "Option::is_none"
    )]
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<RelPath>,
}

/// Launch fields sit at the top level. Paths are relative to the client
/// directory, except `java.dir`, the Java edition relative to the repository
/// root (the platform is appended, see [`crate::manifest::runtime_dir`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileFile {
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
    #[serde(
        default,
        deserialize_with = "java_def",
        skip_serializing_if = "Option::is_none"
    )]
    pub java: Option<JavaRef>,
    /// The Mojang version id the profile is for, such as `1.20.1`. Data only:
    /// the publisher takes the asset index from it, nothing branches on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minecraft_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strict: Vec<RelPath>,
    #[serde(default)]
    pub linked: Linked,
    /// Keeps the profile's ref under `test/`. Not written into the manifest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
    // Arrays of tables go last so the TOML writer can emit the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mod_groups: Vec<ProfileModGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platforms: Vec<ProfilePlatform>,
}

impl ProfileFile {
    pub fn from_toml(text: &str) -> Result<Self, FormatError> {
        Ok(toml::from_str(text)?)
    }

    /// The launch description that goes into the manifest.
    pub fn launch(&self) -> Launch {
        Launch {
            main_class: self.main_class.clone(),
            classpath: self.classpath.clone(),
            module_path: self.module_path.clone(),
            jvm_args: self.jvm_args.clone(),
            game_args: self.game_args.clone(),
            natives_dir: self.natives_dir.clone(),
            working_dir: self.working_dir.clone(),
            auth_jvm_arg: self.auth_jvm_arg.clone(),
            java: self.java.clone(),
            platforms: self
                .platforms
                .iter()
                .map(|p| PlatformLaunch {
                    os: p.os,
                    arch: p.arch,
                    java: p.java.clone(),
                    natives_dir: p.natives_dir.clone(),
                    classpath: p.classpath.clone(),
                    module_path: p.module_path.clone(),
                    jvm_args: p.jvm_args.clone(),
                    game_args: p.game_args.clone(),
                })
                .collect(),
        }
    }
}
