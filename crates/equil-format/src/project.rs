//! `launcher.toml` of a project: what the project's launcher and prestarter
//! are built with, and `Embedded`, the form a build script compiles it into.
//!
//! Every value is checked here and nowhere else; the programs re-parse the
//! embedded text at start with the same code.

use std::fmt::Display;
use std::str::FromStr;

use toml::{Table, Value};
use url::Url;

use crate::paths::ProfileId;
use crate::sign::PublicKey;

#[cfg(any(feature = "embed", test))]
pub mod embed;

/// The file name a build script writes into `OUT_DIR`.
pub const GENERATED_FILE: &str = "equil_project.rs";
/// The environment variable that sets the build number (the CI run).
pub const BUILD_ENV: &str = "EQUIL_BUILD";

/// The logo heights (logical px) and pixel scales the backlight is made for.
pub const BACKLIGHT_SIZES: [(u32, u32); 6] =
    [(48, 1), (48, 2), (100, 1), (100, 2), (116, 1), (116, 2)];

/// The backlight is this many times the logo's height.
const BACKLIGHT_RATIO: f64 = 1.7;

/// The side, in pixels, of the backlight for a logo `height` tall at `scale`.
pub fn backlight_side(height: u32, scale: u32) -> u32 {
    // The result is far below `u32::MAX` for the sizes in `BACKLIGHT_SIZES`;
    // the cast saturates for anything larger.
    (BACKLIGHT_RATIO * f64::from(height)).round() as u32 * scale
}

const DEFAULT_PROJECT_NAME: &str = "equilauncher";
/// A larger cap overflows MiB in a `u32`.
const MAX_RAM_CAP_GB: u32 = u32::MAX / 1024;

const KEYS: [&str; 12] = [
    "backend_url",
    "project_name",
    "public_keys",
    "max_accounts",
    "parallel_downloads",
    "ram_cap_gb",
    "ram_share_percent",
    "hide_to_tray",
    "language",
    "default_language",
    "branding",
    "fonts",
];
const BRANDING_KEYS: [&str; 5] = ["name", "gold", "logo", "backlight", "tray_icon"];
const FONTS_KEYS: [&str; 2] = ["ui", "mono"];

#[derive(Debug, thiserror::Error)]
pub enum ProjectTomlError {
    #[error("invalid TOML: {0}")]
    Syntax(#[from] toml::de::Error),
    /// `key` is dotted (`branding.gold`), with `[i]` for an array element.
    #[error("`{key}`: {reason}")]
    Invalid { key: String, reason: String },
}

/// The language of the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    En,
    Ru,
}

impl FromStr for Language {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "en" => Ok(Self::En),
            "ru" => Ok(Self::Ru),
            _ => Err("expected \"en\" or \"ru\""),
        }
    }
}

/// `[branding]`. Paths are as written, relative to the file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BrandingToml {
    pub name: Option<String>,
    pub logo: Option<String>,
    pub backlight: Option<String>,
    pub tray_icon: Option<String>,
    pub gold: Option<[u8; 3]>,
}

/// `[fonts]`: the files of each family, as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontsToml {
    pub ui: Vec<String>,
    pub mono: Vec<String>,
}

/// A checked `launcher.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectToml {
    pub backend_url: Url,
    pub project_name: String,
    pub public_keys: Vec<PublicKey>,
    pub max_accounts: usize,
    pub parallel_downloads: usize,
    pub ram_cap_gb: u32,
    pub ram_share_percent: u32,
    pub hide_to_tray: bool,
    pub language: Option<Language>,
    pub default_language: Language,
    pub branding: BrandingToml,
    pub fonts: FontsToml,
}

impl ProjectToml {
    /// Reads and checks the text. Unknown keys are not an error here; see
    /// `unknown_keys`.
    pub fn parse(text: &str) -> Result<Self, ProjectTomlError> {
        let table: Table = text.parse()?;
        let root = Section::new(&table, "");
        let branding_table = sub_table(&table, "branding")?;
        let branding = Section::new(&branding_table, "branding.");
        let fonts_table = sub_table(&table, "fonts")?;
        let fonts = Section::new(&fonts_table, "fonts.");

        Ok(Self {
            backend_url: root.backend_url()?,
            project_name: root.project_name()?,
            public_keys: root.public_keys()?,
            max_accounts: root.count("max_accounts", 3, u64::from(u32::MAX))? as usize,
            parallel_downloads: root.count("parallel_downloads", 10, u64::from(u32::MAX))? as usize,
            ram_cap_gb: root.count("ram_cap_gb", 16, u64::from(MAX_RAM_CAP_GB))? as u32,
            ram_share_percent: root.range("ram_share_percent", 60, 1, 100)? as u32,
            hide_to_tray: root.flag("hide_to_tray", false)?,
            language: root.language("language")?,
            default_language: root.language("default_language")?.unwrap_or(Language::En),
            branding: BrandingToml {
                name: branding.string("name")?.map(str::to_owned),
                logo: branding.path("logo")?,
                backlight: branding.path("backlight")?,
                tray_icon: branding.path("tray_icon")?,
                gold: branding.gold()?,
            },
            fonts: FontsToml {
                ui: fonts.paths("ui")?,
                mono: fonts.paths("mono")?,
            },
        })
    }

    /// The language the interface starts in: `language`, else
    /// `default_language`.
    pub fn ui_language(&self) -> Language {
        self.language.unwrap_or(self.default_language)
    }
}

/// The keys of `text` this version does not know, dotted (`fonts.body`), in
/// file order. A text that does not parse has none.
pub fn unknown_keys(text: &str) -> Vec<String> {
    let Ok(table) = text.parse::<Table>() else {
        return Vec::new();
    };
    let mut unknown = Vec::new();
    for (key, value) in &table {
        let known: &[&str] = match key.as_str() {
            "branding" => &BRANDING_KEYS,
            "fonts" => &FONTS_KEYS,
            k if KEYS.contains(&k) => continue,
            _ => {
                unknown.push(key.clone());
                continue;
            }
        };
        if let Value::Table(inner) = value {
            unknown.extend(
                inner
                    .keys()
                    .filter(|k| !known.contains(&k.as_str()))
                    .map(|k| format!("{key}.{k}")),
            );
        }
    }
    unknown
}

fn invalid(key: &str, reason: impl Display) -> ProjectTomlError {
    ProjectTomlError::Invalid {
        key: key.to_owned(),
        reason: reason.to_string(),
    }
}

/// The table `key` of `table`, empty when absent.
fn sub_table(table: &Table, key: &str) -> Result<Table, ProjectTomlError> {
    match table.get(key) {
        None => Ok(Table::new()),
        Some(Value::Table(inner)) => Ok(inner.clone()),
        Some(_) => Err(invalid(key, "expected a table")),
    }
}

/// One table of the file; `prefix` is what its keys are named with in errors.
struct Section<'a> {
    table: &'a Table,
    prefix: &'static str,
}

impl<'a> Section<'a> {
    fn new(table: &'a Table, prefix: &'static str) -> Self {
        Self { table, prefix }
    }

    fn name(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    fn string(&self, key: &str) -> Result<Option<&'a str>, ProjectTomlError> {
        match self.table.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s)),
            Some(_) => Err(invalid(&self.name(key), "expected a string")),
        }
    }

    fn required_string(&self, key: &str) -> Result<&'a str, ProjectTomlError> {
        self.string(key)?
            .ok_or_else(|| invalid(&self.name(key), "is required"))
    }

    /// A file path: any string but an empty one.
    fn path(&self, key: &str) -> Result<Option<String>, ProjectTomlError> {
        let Some(path) = self.string(key)? else {
            return Ok(None);
        };
        if path.is_empty() {
            return Err(invalid(&self.name(key), "the path is empty"));
        }
        Ok(Some(path.to_owned()))
    }

    /// One path or an array of them.
    fn paths(&self, key: &str) -> Result<Vec<String>, ProjectTomlError> {
        match self.table.get(key) {
            None => Ok(Vec::new()),
            Some(Value::String(_)) => Ok(self.path(key)?.into_iter().collect()),
            Some(Value::Array(items)) => items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let name = format!("{}[{i}]", self.name(key));
                    match item {
                        Value::String(s) if s.is_empty() => {
                            Err(invalid(&name, "the path is empty"))
                        }
                        Value::String(s) => Ok(s.clone()),
                        _ => Err(invalid(&name, "expected a string")),
                    }
                })
                .collect(),
            Some(_) => Err(invalid(
                &self.name(key),
                "expected a path or an array of paths",
            )),
        }
    }

    fn flag(&self, key: &str, default: bool) -> Result<bool, ProjectTomlError> {
        match self.table.get(key) {
            None => Ok(default),
            Some(Value::Boolean(b)) => Ok(*b),
            Some(_) => Err(invalid(&self.name(key), "expected true or false")),
        }
    }

    /// An integer in `min..=max`.
    fn range(&self, key: &str, default: u64, min: u64, max: u64) -> Result<u64, ProjectTomlError> {
        let value = match self.table.get(key) {
            None => return Ok(default),
            Some(Value::Integer(n)) => *n,
            Some(_) => return Err(invalid(&self.name(key), "expected an integer")),
        };
        match u64::try_from(value) {
            Ok(n) if (min..=max).contains(&n) => Ok(n),
            _ => Err(invalid(
                &self.name(key),
                format!("must be from {min} to {max}, not {value}"),
            )),
        }
    }

    /// An integer from 1 to `max`.
    fn count(&self, key: &str, default: u64, max: u64) -> Result<u64, ProjectTomlError> {
        self.range(key, default, 1, max)
    }

    fn language(&self, key: &str) -> Result<Option<Language>, ProjectTomlError> {
        self.string(key)?
            .map(|s| s.parse().map_err(|reason| invalid(&self.name(key), reason)))
            .transpose()
    }

    fn backend_url(&self) -> Result<Url, ProjectTomlError> {
        let text = self.required_string("backend_url")?;
        let url = Url::parse(text).map_err(|e| invalid("backend_url", e))?;
        match url.scheme() {
            "http" | "https" => Ok(url),
            other => Err(invalid(
                "backend_url",
                format!("the scheme must be http or https, not {other}"),
            )),
        }
    }

    fn project_name(&self) -> Result<String, ProjectTomlError> {
        let name = self.string("project_name")?.unwrap_or(DEFAULT_PROJECT_NAME);
        ProfileId::new(name)
            .map(|_| name.to_owned())
            .map_err(|e| invalid("project_name", e))
    }

    fn public_keys(&self) -> Result<Vec<PublicKey>, ProjectTomlError> {
        match self.table.get("public_keys") {
            None => Ok(Vec::new()),
            Some(Value::Array(items)) => items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let name = format!("public_keys[{i}]");
                    match item {
                        Value::String(s) => s.parse().map_err(|e| invalid(&name, e)),
                        _ => Err(invalid(&name, "expected a base64 string")),
                    }
                })
                .collect(),
            Some(_) => Err(invalid("public_keys", "expected an array of base64 keys")),
        }
    }

    /// `"#rrggbb"`.
    fn gold(&self) -> Result<Option<[u8; 3]>, ProjectTomlError> {
        let Some(text) = self.string("gold")? else {
            return Ok(None);
        };
        let digits = text.strip_prefix('#').filter(|d| d.len() == 6);
        let parsed = digits.and_then(|d| {
            let byte = |i: usize| u8::from_str_radix(d.get(i..i + 2)?, 16).ok();
            Some([byte(0)?, byte(2)?, byte(4)?])
        });
        parsed
            .map(Some)
            .ok_or_else(|| invalid(&self.name("gold"), "expected \"#rrggbb\""))
    }
}

/// A logo the build script embedded.
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedLogo {
    pub svg: &'static [u8],
    pub width: f32,
    pub height: f32,
}

/// The backlight PNG for a logo `logo_height` tall at pixel scale `scale`.
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedBacklight {
    pub logo_height: u32,
    pub scale: u32,
    pub png: &'static [u8],
}

#[derive(Debug, Clone, Copy)]
pub struct EmbeddedFontFile {
    pub weight: u16,
    pub bytes: &'static [u8],
}

/// A font family of the project and its files.
#[derive(Debug, Clone, Copy)]
pub struct EmbeddedFont {
    pub family: &'static str,
    pub files: &'static [EmbeddedFontFile],
}

/// What a build script compiles in: the `launcher.toml` text, the build
/// number and every file the toml names.
#[derive(Debug, Clone, Copy)]
pub struct Embedded {
    pub toml: &'static str,
    pub build: i64,
    pub logo: Option<EmbeddedLogo>,
    pub backlights: &'static [EmbeddedBacklight],
    pub tray_icon_png: Option<&'static [u8]>,
    /// The app icon for the windows: a 128 px square PNG of the logo, or of
    /// the built-in tile. None: the toolkit's default.
    pub icon_png: Option<&'static [u8]>,
    pub ui_font: Option<EmbeddedFont>,
    pub mono_font: Option<EmbeddedFont>,
}
