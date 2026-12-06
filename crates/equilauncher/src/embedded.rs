//! The project configuration a build script compiled in: `project!()` turns
//! the `Embedded` of `$OUT_DIR/equil_project.rs` into a `ProjectConfig`.
//!
//! The `launcher.toml` text is re-parsed at start, with the code that checked
//! it at build time, so a failure here means the build itself was broken.

use std::process::exit;
use std::sync::Arc;

use equil_core::config::CoreConfig;
use equil_format::project::{Embedded, EmbeddedFont, Language, ProjectToml, ProjectTomlError};
use equil_ui::components::{BacklightImage, BrandFont, BrandFonts, Branding, Logo};
use equil_ui::i18n::Lang;
use equil_ui::images::ImageError;
use gpui::{Rgba, SharedString};

use crate::project::ProjectConfig;

/// What generated code names `equil_format::project` as.
pub use equil_format::project as format;

const MIB_PER_GB: u32 = 1024;

#[derive(Debug, thiserror::Error)]
pub enum EmbeddedError {
    #[error("launcher.toml: {0}")]
    Toml(#[from] ProjectTomlError),
    #[error("the logo's size {width} x {height} is not positive")]
    LogoSize { width: f32, height: f32 },
    #[error("cannot build a picture: {0}")]
    Image(#[from] ImageError),
}

/// The configuration of `embedded`.
pub fn try_project_config(embedded: &Embedded) -> Result<ProjectConfig, EmbeddedError> {
    let toml = ProjectToml::parse(embedded.toml)?;
    let ui_language = toml.ui_language();

    let mut core = CoreConfig::new(toml.project_name, toml.backend_url, toml.public_keys);
    core.max_accounts = toml.max_accounts;
    core.parallel_downloads = toml.parallel_downloads;

    let branding = Branding {
        name: toml.branding.name.map(SharedString::from),
        logo: logo(embedded)?,
        gold: toml.branding.gold.map(|[r, g, b]| Rgba {
            r: f32::from(r) / 255.0,
            g: f32::from(g) / 255.0,
            b: f32::from(b) / 255.0,
            a: 1.0,
        }),
        demo: false,
        tray_icon_png: embedded.tray_icon_png.map(Arc::from),
        icon_png: embedded.icon_png.map(Arc::from),
        fonts: BrandFonts {
            ui: embedded.ui_font.map(font),
            mono: embedded.mono_font.map(font),
        },
    };

    Ok(ProjectConfig {
        core,
        build: embedded.build,
        language: match ui_language {
            Language::En => Lang::En,
            Language::Ru => Lang::Ru,
        },
        branding,
        // `parse` keeps the cap below the overflow of MiB in a `u32`.
        ram_cap_mib: toml.ram_cap_gb.saturating_mul(MIB_PER_GB),
        ram_share_percent: toml.ram_share_percent,
        hide_to_tray_default: toml.hide_to_tray,
    })
}

/// The logo with its backlights; backlights without a logo are not used.
fn logo(embedded: &Embedded) -> Result<Option<Logo>, EmbeddedError> {
    let Some(logo) = embedded.logo else {
        return Ok(None);
    };
    let (width, height) = (logo.width, logo.height);
    if !(width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0) {
        return Err(EmbeddedError::LogoSize { width, height });
    }
    let backlights = embedded
        .backlights
        .iter()
        .map(|b| BacklightImage::new(b.logo_height, b.scale, b.png.to_vec()))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Some(Logo::new(
        logo.svg.to_vec(),
        width / height,
        backlights,
    )?))
}

fn font(font: EmbeddedFont) -> BrandFont {
    BrandFont {
        family: font.family.into(),
        files: font.files.iter().map(|f| (f.weight, f.bytes)).collect(),
    }
}

/// `try_project_config` for `project!()`: a broken build prints the reason
/// and exits.
pub fn project_config(embedded: Embedded) -> ProjectConfig {
    match try_project_config(&embedded) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("bad compiled-in configuration: {error}");
            exit(1);
        }
    }
}

/// The project's `ProjectConfig`, from the files `equil_format::project::embed`
/// wrote in the build script.
#[macro_export]
macro_rules! project {
    () => {
        $crate::embedded::project_config({
            use $crate::embedded::format as equil_project;
            include!(concat!(env!("OUT_DIR"), "/equil_project.rs"))
        })
    };
}

#[cfg(test)]
mod tests {
    use equil_format::project::{EmbeddedBacklight, EmbeddedFontFile, EmbeddedLogo};
    use equil_format::sign::SecretKey;

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nbody";
    const TOML_MIN: &str = "backend_url = \"https://play.example.org/\"\n";

    static BACKLIGHTS: [EmbeddedBacklight; 2] = [
        EmbeddedBacklight {
            logo_height: 48,
            scale: 1,
            png: PNG,
        },
        EmbeddedBacklight {
            logo_height: 100,
            scale: 2,
            png: PNG,
        },
    ];
    static UI_FILES: [EmbeddedFontFile; 2] = [
        EmbeddedFontFile {
            weight: 400,
            bytes: b"ui-400",
        },
        EmbeddedFontFile {
            weight: 700,
            bytes: b"ui-700",
        },
    ];
    static MONO_FILES: [EmbeddedFontFile; 1] = [EmbeddedFontFile {
        weight: 400,
        bytes: b"mono-400",
    }];

    fn bare(toml: &'static str) -> Embedded {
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

    #[test]
    fn a_bare_file_maps_to_the_defaults() {
        let config = try_project_config(&bare(TOML_MIN)).unwrap();
        assert_eq!(config.core.project_name, "equilauncher");
        assert_eq!(
            config.core.backend_url.as_str(),
            "https://play.example.org/"
        );
        assert!(config.core.public_keys.is_empty());
        assert_eq!(config.core.max_accounts, 3);
        assert_eq!(config.core.parallel_downloads, 10);
        assert_eq!(config.build, 0);
        assert_eq!(config.language, Lang::En);
        assert_eq!(config.ram_cap_mib, 16 * 1024);
        assert_eq!(config.ram_share_percent, 60);
        assert!(config.hide_to_tray_default);
        let branding = config.branding;
        assert!(branding.name.is_none() && branding.logo.is_none() && branding.gold.is_none());
        assert!(!branding.demo);
        assert!(branding.tray_icon_png.is_none());
        assert!(branding.icon_png.is_none());
        assert_eq!(branding.fonts, BrandFonts::default());
    }

    #[test]
    fn a_hand_built_embedded_maps_every_field() {
        let key = SecretKey::generate().unwrap().public_key();
        let text: &'static str = Box::leak(
            format!(
                r##"
backend_url = "http://127.0.0.1:8080/"
project_name = "proj"
public_keys = ["{key}"]
max_accounts = 4
parallel_downloads = 7
ram_cap_gb = 8
ram_share_percent = 50
hide_to_tray = false
default_language = "ru"
[branding]
name = "Proj"
gold = "#336699"
"##
            )
            .into_boxed_str(),
        );
        let embedded = Embedded {
            toml: text,
            build: 42,
            logo: Some(EmbeddedLogo {
                svg: b"<svg/>",
                width: 200.0,
                height: 100.0,
            }),
            backlights: &BACKLIGHTS,
            tray_icon_png: Some(b"tray"),
            icon_png: Some(b"icon"),
            ui_font: Some(EmbeddedFont {
                family: "Ui Family",
                files: &UI_FILES,
            }),
            mono_font: Some(EmbeddedFont {
                family: "Mono Family",
                files: &MONO_FILES,
            }),
        };
        let config = try_project_config(&embedded).unwrap();

        assert_eq!(config.core.project_name, "proj");
        assert_eq!(config.core.backend_url.as_str(), "http://127.0.0.1:8080/");
        assert_eq!(config.core.public_keys, [key]);
        assert_eq!(config.core.max_accounts, 4);
        assert_eq!(config.core.parallel_downloads, 7);
        assert_eq!(config.build, 42);
        assert_eq!(config.language, Lang::Ru);
        assert_eq!(config.ram_cap_mib, 8 * 1024);
        assert_eq!(config.ram_share_percent, 50);
        assert!(!config.hide_to_tray_default);

        let branding = config.branding;
        assert_eq!(branding.name.as_deref(), Some("Proj"));
        let gold = branding.gold.unwrap();
        let close = |got: f32, want: u8| (got - f32::from(want) / 255.0).abs() < 1e-6;
        assert!(close(gold.r, 0x33) && close(gold.g, 0x66) && close(gold.b, 0x99));
        assert_eq!(gold.a, 1.0);
        assert_eq!(branding.tray_icon_png.as_deref(), Some(b"tray".as_slice()));
        assert_eq!(branding.icon_png.as_deref(), Some(b"icon".as_slice()));
        let logo = branding.logo.unwrap();
        assert_eq!(logo.aspect, 2.0);
        let sizes: Vec<_> = logo
            .backlight
            .iter()
            .map(|b| (b.logo_height, b.scale))
            .collect();
        assert_eq!(sizes, [(48, 1), (100, 2)]);
        let ui = branding.fonts.ui.unwrap();
        assert_eq!(ui.family, "Ui Family");
        assert_eq!(ui.files, [(400, b"ui-400".as_slice()), (700, b"ui-700")]);
        let mono = branding.fonts.mono.unwrap();
        assert_eq!(mono.family, "Mono Family");
        assert_eq!(mono.files, [(400, b"mono-400".as_slice())]);
    }

    #[test]
    fn a_bad_toml_is_rejected_naming_its_key() {
        let error = try_project_config(&bare("backend_url = \"ftp://x/\""))
            .err()
            .unwrap();
        assert!(matches!(
            error,
            EmbeddedError::Toml(ProjectTomlError::Invalid { ref key, .. }) if key == "backend_url"
        ));
        assert!(error.to_string().contains("backend_url"), "{error}");
        assert!(try_project_config(&bare("backend_url = ")).is_err());
    }

    #[test]
    fn a_non_positive_logo_size_is_rejected() {
        for (width, height) in [(0.0, 10.0), (10.0, 0.0), (-1.0, 10.0), (f32::NAN, 10.0)] {
            let embedded = Embedded {
                logo: Some(EmbeddedLogo {
                    svg: b"<svg/>",
                    width,
                    height,
                }),
                ..bare(TOML_MIN)
            };
            assert!(
                matches!(
                    try_project_config(&embedded),
                    Err(EmbeddedError::LogoSize { .. })
                ),
                "{width} x {height}"
            );
        }
    }

    #[test]
    fn a_bad_backlight_picture_is_an_error() {
        static BAD: [EmbeddedBacklight; 1] = [EmbeddedBacklight {
            logo_height: 48,
            scale: 1,
            png: b"not a png",
        }];
        let embedded = Embedded {
            logo: Some(EmbeddedLogo {
                svg: b"<svg/>",
                width: 1.0,
                height: 1.0,
            }),
            backlights: &BAD,
            ..bare(TOML_MIN)
        };
        assert!(matches!(
            try_project_config(&embedded),
            Err(EmbeddedError::Image(_))
        ));
    }

    #[test]
    fn backlights_without_a_logo_are_left_out() {
        let embedded = Embedded {
            backlights: &BACKLIGHTS,
            ..bare(TOML_MIN)
        };
        assert!(
            try_project_config(&embedded)
                .unwrap()
                .branding
                .logo
                .is_none()
        );
    }
}
