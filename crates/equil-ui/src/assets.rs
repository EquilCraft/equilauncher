//! Compiled-in assets: the icons through GPUI's asset source and the fonts
//! through the text system. Nothing is read from disk or the network.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{App, AssetSource, SharedString};

use crate::components::BrandFonts;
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

/// The font files to register, in order: the embedded ones, then the
/// project's UI family, then its monospaced one.
fn font_bytes(project: &BrandFonts) -> Vec<&'static [u8]> {
    let embedded = FONT_FILES.iter().map(|(_, bytes)| *bytes);
    let project = [&project.ui, &project.mono]
        .into_iter()
        .flatten()
        .flat_map(|font| font.files.iter().map(|(_, bytes)| *bytes));
    embedded.chain(project).collect()
}

/// Registers the embedded fonts and then the project's with the text system.
pub fn load_fonts(cx: &mut App, project: &BrandFonts) -> Result<()> {
    let fonts = font_bytes(project).into_iter().map(Cow::Borrowed).collect();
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
    fn project_fonts_register_after_the_embedded_ones() {
        use crate::components::BrandFont;

        let font = |family: &str, files: Vec<(u16, &'static [u8])>| BrandFont {
            family: family.to_owned().into(),
            files,
        };
        let fonts = BrandFonts {
            ui: Some(font("Ui", vec![(400, b"ui-regular"), (700, b"ui-bold")])),
            mono: Some(font("Mono", vec![(400, b"mono")])),
        };
        let bytes = font_bytes(&fonts);
        let embedded = FONT_FILES.len();
        assert_eq!(bytes.len(), embedded + 3);
        for (got, (_, want)) in bytes.iter().zip(FONT_FILES) {
            assert_eq!(*got, want);
        }
        assert_eq!(
            bytes[embedded..],
            [b"ui-regular".as_slice(), b"ui-bold", b"mono"]
        );
        assert_eq!(font_bytes(&BrandFonts::default()).len(), embedded);
    }

    #[test]
    fn font_files_carry_a_truetype_header() {
        for (name, bytes) in FONT_FILES {
            // sfnt version 1.0 of TrueType outlines.
            assert_eq!(bytes[..4], [0x00, 0x01, 0x00, 0x00], "{name}");
        }
    }
}
