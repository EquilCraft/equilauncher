//! The compiled-in project configuration.

use equil_format::project::{Embedded, EmbeddedFont, ProjectToml, ProjectTomlError};
use equil_format::sign::PublicKey;
use reqwest::Url;

use crate::model::Lang;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("the compiled-in launcher.toml is invalid: {0}")]
    Project(#[from] ProjectTomlError),
}

/// The project's look, as far as the prestarter's window uses it.
#[derive(Debug, Clone, Default)]
pub struct Branding {
    /// The name the window shows; `project_name` when unset.
    pub name: Option<String>,
    pub gold: Option<[u8; 3]>,
    pub ui_font: Option<EmbeddedFont>,
    /// The app icon, a PNG, for the window.
    pub icon_png: Option<&'static [u8]>,
    /// The mark the window shows, a PNG: the app icon when it is the logo.
    /// None without `branding.logo`, and the window draws the "eq" tile.
    pub mark_png: Option<&'static [u8]>,
}

/// What the build of this project fixed at compile time.
#[derive(Debug, Clone)]
pub struct Config {
    pub project_name: String,
    /// The one URL the prestarter knows; every other URL comes from the backend.
    pub backend_url: Url,
    pub public_keys: Vec<PublicKey>,
    pub lang: Lang,
    pub branding: Branding,
}

impl Config {
    /// Parses the `launcher.toml` the build embedded. The file was checked at
    /// build time; a failure here means a broken build.
    pub fn from_embedded(project: &Embedded) -> Result<Self, ConfigError> {
        let toml = ProjectToml::parse(project.toml)?;
        Ok(Self {
            lang: toml.ui_language().into(),
            branding: Branding {
                name: toml.branding.name,
                gold: toml.branding.gold,
                ui_font: project.ui_font,
                icon_png: project.icon_png,
                // The icon is the logo drawn whole on a transparent square.
                mark_png: toml.branding.logo.as_ref().and(project.icon_png),
            },
            project_name: toml.project_name,
            backend_url: toml.backend_url,
            public_keys: toml.public_keys,
        })
    }
}

#[cfg(test)]
mod tests {
    use equil_format::project::EmbeddedFontFile;

    use super::*;
    use crate::test_support;

    const MINIMAL: &str = "backend_url = \"https://api.example.org/base\"\n";

    fn embedded(toml: &'static str) -> Embedded {
        Embedded {
            toml,
            build: 0,
            logo: None,
            backlights: &[],
            tray_icon_png: None,
            icon_png: None,
            ui_font: None,
            mono_font: None,
        }
    }

    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    #[test]
    fn defaults() {
        let c = Config::from_embedded(&embedded(MINIMAL)).unwrap();
        assert_eq!(c.project_name, "equilauncher");
        assert_eq!(c.backend_url.as_str(), "https://api.example.org/base");
        assert!(c.public_keys.is_empty());
        assert_eq!(c.lang, Lang::En);
        assert_eq!(c.branding.name, None);
        assert_eq!(c.branding.gold, None);
        assert!(c.branding.ui_font.is_none());
        assert!(c.branding.icon_png.is_none());
        assert!(c.branding.mark_png.is_none());
    }

    #[test]
    fn every_value() {
        let a = test_support::key().public_key();
        let b = test_support::other_key().public_key();
        let toml = leak(format!(
            "backend_url = \"https://api.example.org/base\"\n\
             project_name = \"demo\"\n\
             public_keys = [\"{a}\", \"{b}\"]\n\
             language = \"ru\"\n\
             [branding]\n\
             name = \"Demo Craft\"\n\
             gold = \"#102030\"\n\
             logo = \"branding/logo.svg\"\n"
        ));
        static FILES: [EmbeddedFontFile; 1] = [EmbeddedFontFile {
            weight: 400,
            bytes: b"font",
        }];
        let mut project = embedded(toml);
        project.ui_font = Some(EmbeddedFont {
            family: "Demo Sans",
            files: &FILES,
        });
        project.icon_png = Some(b"icon");
        let c = Config::from_embedded(&project).unwrap();
        assert_eq!(c.project_name, "demo");
        assert_eq!(c.backend_url.as_str(), "https://api.example.org/base");
        assert_eq!(c.public_keys, vec![a, b]);
        assert_eq!(c.lang, Lang::Ru);
        assert_eq!(c.branding.name.as_deref(), Some("Demo Craft"));
        assert_eq!(c.branding.gold, Some([0x10, 0x20, 0x30]));
        let font = c.branding.ui_font.unwrap();
        assert_eq!(font.family, "Demo Sans");
        assert_eq!(font.files.len(), 1);
        assert_eq!(c.branding.icon_png, Some(b"icon".as_slice()));
        assert_eq!(c.branding.mark_png, Some(b"icon".as_slice()));
    }

    #[test]
    fn without_a_logo_the_icon_is_not_the_mark() {
        // The icon of a project without a logo is the built-in "eq" tile,
        // which the window draws itself.
        let mut project = embedded(MINIMAL);
        project.icon_png = Some(b"icon");
        let c = Config::from_embedded(&project).unwrap();
        assert_eq!(c.branding.icon_png, Some(b"icon".as_slice()));
        assert!(c.branding.mark_png.is_none());
    }

    #[test]
    fn the_language_falls_back_to_default_language() {
        let ru = leak(format!("{MINIMAL}default_language = \"ru\"\n"));
        assert_eq!(Config::from_embedded(&embedded(ru)).unwrap().lang, Lang::Ru);
        // `language` wins over `default_language`.
        let both = leak(format!("{ru}language = \"en\"\n"));
        assert_eq!(
            Config::from_embedded(&embedded(both)).unwrap().lang,
            Lang::En
        );
    }

    #[test]
    fn a_bad_toml_is_an_error() {
        for bad in [
            "backend_url = ",
            "project_name = \"demo\"\n",
            "backend_url = \"not a url\"\n",
            "backend_url = \"https://a.example\"\npublic_keys = [\"AAAA\"]\n",
            "backend_url = \"https://a.example\"\nlanguage = \"de\"\n",
        ] {
            assert!(
                matches!(
                    Config::from_embedded(&embedded(bad)),
                    Err(ConfigError::Project(_))
                ),
                "{bad:?}"
            );
        }
    }
}
