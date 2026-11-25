//! Compiled-in assets: the icons through GPUI's asset source and the fonts
//! through the text system. Nothing is read from disk or the network.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

use crate::icon::IconName;

/// The embedded font files, subset as `assets/fonts/README.md` says.
pub const FONT_FILES: [(&str, &[u8]); 5] = [
    (
        "Inter-Light.ttf",
        include_bytes!("../assets/fonts/Inter-Light.ttf"),
    ),
    (
        "Inter-Regular.ttf",
        include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    ),
    (
        "Inter-Medium.ttf",
        include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    ),
    (
        "Inter-SemiBold.ttf",
        include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
    ),
    (
        "JetBrainsMono-Regular.ttf",
        include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    ),
];

/// GPUI's asset source: serves the icons by their `IconName::path()`.
#[derive(Clone, Copy, Debug, Default)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(IconName::ALL
            .iter()
            .find(|name| name.path() == path)
            .map(|name| Cow::Borrowed(name.svg_bytes())))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(IconName::ALL
            .iter()
            .filter(|name| name.path().starts_with(path))
            .map(|name| SharedString::from(name.path()))
            .collect())
    }
}

/// Registers the embedded fonts with the text system.
pub fn load_fonts(cx: &mut App) -> Result<()> {
    let fonts = FONT_FILES
        .iter()
        .map(|(_, bytes)| Cow::Borrowed(*bytes))
        .collect();
    cx.text_system().add_fonts(fonts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_path_resolves() {
        for name in IconName::ALL {
            let loaded = Assets.load(name.path()).unwrap();
            assert_eq!(loaded.as_deref(), Some(name.svg_bytes()), "{}", name.path());
        }
    }

    #[test]
    fn unknown_paths_do_not_resolve() {
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
        assert!(Assets.load("").unwrap().is_none());
    }

    #[test]
    fn list_returns_the_icons() {
        let all = Assets.list("icons/").unwrap();
        assert_eq!(all.len(), IconName::ALL.len());
        assert!(Assets.list("fonts/").unwrap().is_empty());
    }

    #[test]
    fn font_files_carry_a_truetype_header() {
        for (name, bytes) in FONT_FILES {
            // sfnt version 1.0 of TrueType outlines.
            assert_eq!(bytes[..4], [0x00, 0x01, 0x00, 0x00], "{name}");
        }
    }
}
