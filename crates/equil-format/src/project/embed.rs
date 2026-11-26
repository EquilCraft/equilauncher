//! The build-script side of `launcher.toml`: checks the file and the files it
//! names, scales the backlight and writes the Rust expression that compiles
//! them in. A project's whole `build.rs` is `build_script`, or
//! `prestarter_build_script` for its prestarter, which compiles in only what
//! it draws.

mod backlight;
mod font;
mod generate;
mod svg;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::{env, fs};

use super::{
    BACKLIGHT_SIZES, BUILD_ENV, GENERATED_FILE, ProjectToml, ProjectTomlError, backlight_side,
    unknown_keys,
};
use generate::{Backlight, Font, Logo, Parts};

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("{0}")]
    Toml(#[from] ProjectTomlError),
    #[error("cannot read {}: {source}", path.display())]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("cannot write {}: {source}", path.display())]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    /// A file the toml names under `key` is unusable.
    #[error("`{key}` ({}): {reason}", path.display())]
    Asset {
        key: String,
        path: PathBuf,
        reason: String,
    },
    #[error("the path {0:?} is not valid UTF-8")]
    NonUtf8Path(PathBuf),
    #[error("{BUILD_ENV} must be an integer, not {0:?}")]
    Build(String),
    #[error("the environment variable {0} is not set")]
    MissingEnv(&'static str),
    #[error("the environment variable {0} is not valid UTF-8")]
    NonUnicodeEnv(&'static str),
}

/// What `embed` read and what it found worth a warning.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedReport {
    /// Every file the output depends on, as absolute paths.
    pub inputs: Vec<PathBuf>,
    pub warnings: Vec<String>,
}

/// What an embedding is for: the launcher compiles in every part of
/// `launcher.toml`, the prestarter only what it draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedFor {
    Launcher,
    Prestarter,
}

/// The whole `build.rs` of a project's launcher: embeds `toml` into `$OUT_DIR`
/// and tells Cargo what to rerun on and what to warn about.
pub fn build_script(toml: &Path) -> Result<(), EmbedError> {
    build_script_for(EmbedFor::Launcher, toml)
}

/// The whole `build.rs` of a project's prestarter: like `build_script`, but
/// compiles in only the toml, the build number and `fonts.ui`.
pub fn prestarter_build_script(toml: &Path) -> Result<(), EmbedError> {
    build_script_for(EmbedFor::Prestarter, toml)
}

fn build_script_for(what: EmbedFor, toml: &Path) -> Result<(), EmbedError> {
    let out_dir = env::var_os("OUT_DIR").ok_or(EmbedError::MissingEnv("OUT_DIR"))?;
    let build = match env::var(BUILD_ENV) {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(env::VarError::NotUnicode(_)) => return Err(EmbedError::NonUnicodeEnv(BUILD_ENV)),
    };
    let report = embed_for(what, toml, Path::new(&out_dir), build.as_deref())?;
    for input in &report.inputs {
        println!("cargo:rerun-if-changed={}", input.display());
    }
    println!("cargo:rerun-if-env-changed={BUILD_ENV}");
    for warning in &report.warnings {
        println!("cargo:warning={warning}");
    }
    Ok(())
}

/// Checks `toml` and the files it names, then writes `GENERATED_FILE` and the
/// scaled backlights into `out_dir`. `build` is the text of `EQUIL_BUILD`.
pub fn embed(toml: &Path, out_dir: &Path, build: Option<&str>) -> Result<EmbedReport, EmbedError> {
    embed_for(EmbedFor::Launcher, toml, out_dir, build)
}

/// `embed` for `what`. The prestarter never reads `branding.logo`,
/// `branding.backlight`, `branding.tray_icon` or `fonts.mono`: they are not
/// inputs, no backlight is written and their parts of the output are empty.
pub fn embed_for(
    what: EmbedFor,
    toml: &Path,
    out_dir: &Path,
    build: Option<&str>,
) -> Result<EmbedReport, EmbedError> {
    let toml = absolute(toml)?;
    let out_dir = absolute(out_dir)?;
    let text = read_text(&toml)?;
    let config = ProjectToml::parse(&text)?;
    let build = match build {
        None => 0,
        Some(value) => value
            .parse::<i64>()
            .map_err(|_| EmbedError::Build(value.to_owned()))?,
    };

    let mut warnings: Vec<String> = unknown_keys(&text)
        .into_iter()
        .map(|key| format!("launcher.toml: unknown key `{key}`"))
        .collect();
    if config.public_keys.is_empty() {
        warnings.push("launcher.toml: `public_keys` is empty, no manifest can be trusted".into());
    }

    let base = toml.parent().unwrap_or(Path::new("")).to_owned();
    let mut inputs = vec![toml.clone()];
    let mut ctx = Context {
        base: &base,
        inputs: &mut inputs,
        warnings: &mut warnings,
    };

    let (logo, backlights, tray_icon, mono_font) = match what {
        EmbedFor::Launcher => {
            let logo = ctx.logo(config.branding.logo.as_deref())?;
            let backlights = ctx.backlights(
                config.branding.backlight.as_deref(),
                logo.is_some(),
                &out_dir,
            )?;
            let tray_icon = ctx.tray_icon(config.branding.tray_icon.as_deref())?;
            let mono_font = ctx.font("fonts.mono", &config.fonts.mono)?;
            (logo, backlights, tray_icon, mono_font)
        }
        EmbedFor::Prestarter => (None, Vec::new(), None, None),
    };
    let ui_font = ctx.font("fonts.ui", &config.fonts.ui)?;

    let parts = Parts {
        toml,
        build,
        logo,
        backlights,
        tray_icon,
        ui_font,
        mono_font,
    };
    let generated = out_dir.join(GENERATED_FILE);
    write(&generated, generate::generate(&parts)?.as_bytes())?;
    Ok(EmbedReport { inputs, warnings })
}

fn absolute(path: &Path) -> Result<PathBuf, EmbedError> {
    std::path::absolute(path).map_err(|source| EmbedError::Read {
        path: path.to_owned(),
        source,
    })
}

fn read(path: &Path) -> Result<Vec<u8>, EmbedError> {
    fs::read(path).map_err(|source| EmbedError::Read {
        path: path.to_owned(),
        source,
    })
}

fn read_text(path: &Path) -> Result<String, EmbedError> {
    fs::read_to_string(path).map_err(|source| EmbedError::Read {
        path: path.to_owned(),
        source,
    })
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), EmbedError> {
    fs::write(path, bytes).map_err(|source| EmbedError::Write {
        path: path.to_owned(),
        source,
    })
}

/// The files of one `launcher.toml`, read relative to its directory.
struct Context<'a> {
    base: &'a Path,
    inputs: &'a mut Vec<PathBuf>,
    warnings: &'a mut Vec<String>,
}

impl Context<'_> {
    /// Resolves `relative`, records it as an input and reads it.
    fn load(&mut self, relative: &str) -> Result<(PathBuf, Vec<u8>), EmbedError> {
        let path = self.base.join(relative);
        let bytes = read(&path)?;
        self.inputs.push(path.clone());
        Ok((path, bytes))
    }

    fn logo(&mut self, relative: Option<&str>) -> Result<Option<Logo>, EmbedError> {
        let Some(relative) = relative else {
            return Ok(None);
        };
        let key = "branding.logo";
        let (path, bytes) = self.load(relative)?;
        let asset = |reason: String| EmbedError::Asset {
            key: key.to_owned(),
            path: path.clone(),
            reason,
        };
        let text = std::str::from_utf8(&bytes).map_err(|_| asset("not UTF-8 text".into()))?;
        let (width, height) = svg::size(text).map_err(asset)?;
        Ok(Some(Logo {
            path,
            width,
            height,
        }))
    }

    fn backlights(
        &mut self,
        relative: Option<&str>,
        has_logo: bool,
        out_dir: &Path,
    ) -> Result<Vec<Backlight>, EmbedError> {
        let Some(relative) = relative else {
            return Ok(Vec::new());
        };
        let key = "branding.backlight";
        let path = self.base.join(relative);
        if !has_logo {
            self.inputs.push(path);
            self.warnings.push(format!(
                "launcher.toml: `{key}` is set without `branding.logo`, so it is not embedded"
            ));
            return Ok(Vec::new());
        }
        let (path, bytes) = self.load(relative)?;
        let asset = |reason: String| EmbedError::Asset {
            key: key.to_owned(),
            path: path.clone(),
            reason,
        };
        let source = backlight::decode(&bytes).map_err(asset)?;
        let (width, height) = source.dimensions();
        if width != height {
            self.warnings.push(format!(
                "launcher.toml: `{key}` is {width}x{height}, not square; it is stretched"
            ));
        }
        if width.min(height) < backlight::MIN_SIDE {
            self.warnings.push(format!(
                "launcher.toml: `{key}` is {width}x{height}, under {min}x{min}; \
                 the largest size is scaled up and may look soft",
                min = backlight::MIN_SIDE
            ));
        }
        BACKLIGHT_SIZES
            .into_iter()
            .map(|(logo_height, scale)| {
                let side = backlight_side(logo_height, scale);
                let png = backlight::encode(&backlight::scale(&source, side)).map_err(asset)?;
                let file = out_dir.join(format!("backlight-{logo_height}@{scale}x.png"));
                write(&file, &png)?;
                Ok(Backlight {
                    logo_height,
                    scale,
                    path: file,
                })
            })
            .collect()
    }

    fn tray_icon(&mut self, relative: Option<&str>) -> Result<Option<PathBuf>, EmbedError> {
        let Some(relative) = relative else {
            return Ok(None);
        };
        let (path, bytes) = self.load(relative)?;
        if !bytes.starts_with(&PNG_SIGNATURE) {
            return Err(EmbedError::Asset {
                key: "branding.tray_icon".into(),
                path,
                reason: "not a PNG file".into(),
            });
        }
        Ok(Some(path))
    }

    /// The first family of `files`; the files of other families are dropped
    /// with a warning.
    fn font(&mut self, key: &str, files: &[String]) -> Result<Option<Font>, EmbedError> {
        let mut family: Option<String> = None;
        let mut loaded = Vec::new();
        let mut skipped: Vec<String> = Vec::new();
        for (i, relative) in files.iter().enumerate() {
            let (path, bytes) = self.load(relative)?;
            let info = font::read(&bytes).map_err(|reason| EmbedError::Asset {
                key: format!("{key}[{i}]"),
                path: path.clone(),
                reason,
            })?;
            match &family {
                None => family = Some(info.family),
                Some(first) if *first == info.family => {}
                Some(_) => {
                    if !skipped.contains(&info.family) {
                        skipped.push(info.family);
                    }
                    continue;
                }
            }
            loaded.push((info.weight, path));
        }
        let Some(family) = family else {
            return Ok(None);
        };
        for other in skipped {
            self.warnings.push(format!(
                "launcher.toml: `{key}` mixes the families \"{family}\" and \"{other}\"; \
                 only \"{family}\" is used"
            ));
        }
        Ok(Some(Font {
            family,
            files: loaded,
        }))
    }
}
