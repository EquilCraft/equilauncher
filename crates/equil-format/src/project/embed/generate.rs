//! The text of `equil_project.rs`: one `equil_project::Embedded` expression.

use std::path::{Path, PathBuf};

use super::EmbedError;

pub struct Logo {
    pub path: PathBuf,
    pub width: f32,
    pub height: f32,
}

pub struct Backlight {
    pub logo_height: u32,
    pub scale: u32,
    pub path: PathBuf,
}

pub struct Font {
    pub family: String,
    /// The weight and the path of each file.
    pub files: Vec<(u16, PathBuf)>,
}

pub struct Parts {
    pub toml: PathBuf,
    pub build: i64,
    pub logo: Option<Logo>,
    pub backlights: Vec<Backlight>,
    pub tray_icon: Option<PathBuf>,
    /// The window icon PNG.
    pub icon_png: PathBuf,
    pub ui_font: Option<Font>,
    pub mono_font: Option<Font>,
}

/// A Rust string literal of an absolute path.
fn literal(path: &Path) -> Result<String, EmbedError> {
    path.to_str()
        .map(|text| format!("{text:?}"))
        .ok_or_else(|| EmbedError::NonUtf8Path(path.to_owned()))
}

fn bytes(path: &Path) -> Result<String, EmbedError> {
    Ok(format!("include_bytes!({})", literal(path)?))
}

fn font(font: &Option<Font>) -> Result<String, EmbedError> {
    let Some(font) = font else {
        return Ok("None".into());
    };
    let files = font
        .files
        .iter()
        .map(|(weight, path)| {
            Ok(format!(
                "equil_project::EmbeddedFontFile {{ weight: {weight}, bytes: {} }}, ",
                bytes(path)?
            ))
        })
        .collect::<Result<String, EmbedError>>()?;
    Ok(format!(
        "Some(equil_project::EmbeddedFont {{ family: {:?}, files: &[{files}] }})",
        font.family
    ))
}

pub fn generate(parts: &Parts) -> Result<String, EmbedError> {
    let logo = match &parts.logo {
        None => "None".to_owned(),
        Some(logo) => format!(
            "Some(equil_project::EmbeddedLogo {{ svg: {}, width: {:?}f32, height: {:?}f32 }})",
            bytes(&logo.path)?,
            logo.width,
            logo.height
        ),
    };
    let backlights = parts
        .backlights
        .iter()
        .map(|backlight| {
            Ok(format!(
                "        equil_project::EmbeddedBacklight {{ logo_height: {}, scale: {}, png: {} }},\n",
                backlight.logo_height,
                backlight.scale,
                bytes(&backlight.path)?
            ))
        })
        .collect::<Result<String, EmbedError>>()?;
    let tray_icon = match &parts.tray_icon {
        None => "None".to_owned(),
        Some(path) => format!("Some({})", bytes(path)?),
    };
    Ok(format!(
        "equil_project::Embedded {{\n\
         \x20   toml: include_str!({}),\n\
         \x20   build: {}i64,\n\
         \x20   logo: {logo},\n\
         \x20   backlights: &[\n{backlights}    ],\n\
         \x20   tray_icon_png: {tray_icon},\n\
         \x20   icon_png: Some({}),\n\
         \x20   ui_font: {},\n\
         \x20   mono_font: {},\n\
         }}\n",
        literal(&parts.toml)?,
        parts.build,
        bytes(&parts.icon_png)?,
        font(&parts.ui_font)?,
        font(&parts.mono_font)?,
    ))
}
