use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use image::{ImageFormat, Rgba, RgbaImage};
use tempfile::TempDir;

use super::*;
use crate::sign::SecretKey;

const LOGO_SVG: &str = r#"<?xml version="1.0"?>
<!-- <svg width="1" height="1"> -->
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 40"><rect/></svg>"#;

fn fonts_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../equil-ui/assets/fonts")
}

fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> Rgba<u8>) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, pixel);
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn key() -> String {
    SecretKey::generate().unwrap().public_key().to_string()
}

/// A project directory: `launcher.toml` plus the files it names.
struct Project {
    dir: TempDir,
    out: TempDir,
}

impl Project {
    /// A complete project, every part present.
    fn full() -> Self {
        let project = Self::with_toml(&format!(
            r##"
backend_url = "https://example.com"
public_keys = ["{}"]

[branding]
name = "Example"
gold = "#d4af37"
logo = "branding/logo.svg"
backlight = "branding/backlight.png"
tray_icon = "branding/tray.png"

[fonts]
ui = ["fonts/Inter-Regular.ttf", "fonts/Inter-Medium.ttf"]
mono = "fonts/JetBrainsMono-Regular.ttf"
"##,
            key()
        ));
        project.put("branding/logo.svg", LOGO_SVG.as_bytes());
        project.put("branding/backlight.png", &square_backlight(500));
        project.put(
            "branding/tray.png",
            &png(32, 32, |_, _| Rgba([1, 2, 3, 255])),
        );
        for name in [
            "Inter-Regular.ttf",
            "Inter-Medium.ttf",
            "JetBrainsMono-Regular.ttf",
        ] {
            project.put(
                &format!("fonts/{name}"),
                &fs::read(fonts_dir().join(name)).unwrap(),
            );
        }
        project
    }

    fn with_toml(toml: &str) -> Self {
        let project = Self {
            dir: TempDir::new().unwrap(),
            out: TempDir::new().unwrap(),
        };
        project.put("launcher.toml", toml.as_bytes());
        project
    }

    fn put(&self, relative: &str, bytes: &[u8]) {
        let path = self.dir.path().join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.dir.path().join(relative)
    }

    fn embed(&self, build: Option<&str>) -> Result<EmbedReport, EmbedError> {
        embed(&self.path("launcher.toml"), self.out.path(), build)
    }

    fn generated(&self) -> String {
        fs::read_to_string(self.out.path().join(GENERATED_FILE)).unwrap()
    }
}

fn square_backlight(side: u32) -> Vec<u8> {
    png(side, side, |_, _| Rgba([255, 255, 255, 255]))
}

fn warnings_with(report: &EmbedReport, needle: &str) -> usize {
    report
        .warnings
        .iter()
        .filter(|w| w.contains(needle))
        .count()
}

fn error(result: Result<EmbedReport, EmbedError>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn a_full_project_embeds_every_part() {
    let project = Project::full();
    let report = project.embed(None).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);

    let text = project.generated();
    assert!(text.starts_with("equil_project::Embedded {"));
    assert!(text.contains(&format!(
        "toml: include_str!({:?})",
        project.path("launcher.toml").to_str().unwrap()
    )));
    assert!(text.contains("build: 0i64"));
    assert!(text.contains("equil_project::EmbeddedLogo"));
    assert!(text.contains("width: 120.0f32, height: 40.0f32"));
    for (height, scale, side) in [
        (48, 1, 82),
        (48, 2, 164),
        (100, 1, 170),
        (100, 2, 340),
        (116, 1, 197),
        (116, 2, 394),
    ] {
        let file = project
            .out
            .path()
            .join(format!("backlight-{height}@{scale}x.png"));
        assert!(text.contains(&format!(
            "logo_height: {height}, scale: {scale}, png: include_bytes!({:?})",
            file.to_str().unwrap()
        )));
        let decoded = backlight::decode(&fs::read(file).unwrap()).unwrap();
        assert_eq!(decoded.dimensions(), (side, side));
    }
    assert!(text.contains("tray_icon_png: Some(include_bytes!("));
    assert!(text.contains("family: \"Inter\""));
    assert_eq!(text.matches("weight: 400").count(), 2); // Inter Regular, JetBrains Mono
    assert!(text.contains("weight: 500"));
    assert!(text.contains("family: \"JetBrains Mono\""));
    assert!(text.contains("Inter-Medium.ttf"));
}

#[test]
fn inputs_list_every_file() {
    let project = Project::full();
    let report = project.embed(None).unwrap();
    let expected: BTreeSet<PathBuf> = [
        "launcher.toml",
        "branding/logo.svg",
        "branding/backlight.png",
        "branding/tray.png",
        "fonts/Inter-Regular.ttf",
        "fonts/Inter-Medium.ttf",
        "fonts/JetBrainsMono-Regular.ttf",
    ]
    .iter()
    .map(|p| project.path(p))
    .collect();
    assert_eq!(
        report.inputs.iter().cloned().collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(report.inputs.len(), expected.len());
}

#[test]
fn the_prestarter_embeds_only_the_toml_the_build_and_the_ui_font() {
    let project = Project::full();
    let report = embed_for(
        EmbedFor::Prestarter,
        &project.path("launcher.toml"),
        project.out.path(),
        Some("5"),
    )
    .unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let expected: BTreeSet<PathBuf> = [
        "launcher.toml",
        "fonts/Inter-Regular.ttf",
        "fonts/Inter-Medium.ttf",
    ]
    .iter()
    .map(|p| project.path(p))
    .collect();
    assert_eq!(
        report.inputs.iter().cloned().collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(report.inputs.len(), expected.len());

    let backlights: Vec<_> = fs::read_dir(project.out.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with("backlight"))
        .collect();
    assert!(backlights.is_empty(), "{backlights:?}");

    let text = project.generated();
    assert!(text.contains("build: 5i64"));
    assert!(text.contains("logo: None"));
    assert!(text.contains("backlights: &[\n    ]"));
    assert!(text.contains("tray_icon_png: None"));
    assert!(text.contains("mono_font: None"));
    assert!(!text.contains("JetBrains"));
    assert!(text.contains("family: \"Inter\""));
    assert!(text.contains("Inter-Medium.ttf"));
}

#[test]
fn embed_is_embed_for_the_launcher() {
    let project = Project::full();
    let report = project.embed(Some("3")).unwrap();
    let text = project.generated();
    let again = embed_for(
        EmbedFor::Launcher,
        &project.path("launcher.toml"),
        project.out.path(),
        Some("3"),
    )
    .unwrap();
    assert_eq!(report, again);
    assert_eq!(text, project.generated());
}

#[test]
fn a_missing_logo_fails_the_launcher_and_not_the_prestarter() {
    let project =
        Project::with_toml("backend_url = \"https://e.com\"\n[branding]\nlogo = \"nope.svg\"\n");
    let toml = project.path("launcher.toml");
    let message = error(project.embed(None));
    assert!(message.contains("nope.svg"), "{message}");
    let report = embed_for(EmbedFor::Prestarter, &toml, project.out.path(), None).unwrap();
    assert_eq!(report.inputs, vec![toml]);
}

#[test]
fn an_invalid_value_fails_both() {
    let project = Project::with_toml("backend_url = \"ftp://e.com\"\n");
    let toml = project.path("launcher.toml");
    for what in [EmbedFor::Launcher, EmbedFor::Prestarter] {
        let message = error(embed_for(what, &toml, project.out.path(), None));
        assert!(message.contains("`backend_url`"), "{message}");
        let message = error(embed_for(what, &toml, project.out.path(), Some("x")));
        assert!(message.contains("`backend_url`"), "{message}");
    }
    project.put("launcher.toml", b"backend_url = \"https://e.com\"\n");
    for what in [EmbedFor::Launcher, EmbedFor::Prestarter] {
        let message = error(embed_for(what, &toml, project.out.path(), Some("x")));
        assert!(message.contains(BUILD_ENV), "{message}");
    }
}

#[test]
fn the_prestarter_keeps_the_toml_warnings_and_leaves_the_rest_to_the_launcher() {
    let project = Project::with_toml(
        "backend_url = \"https://e.com\"\nbogus = 1\n[branding]\nbacklight = \"b.png\"\n",
    );
    let report = embed_for(
        EmbedFor::Prestarter,
        &project.path("launcher.toml"),
        project.out.path(),
        None,
    )
    .unwrap();
    assert_eq!(warnings_with(&report, "unknown key `bogus`"), 1);
    assert_eq!(warnings_with(&report, "`public_keys` is empty"), 1);
    assert_eq!(warnings_with(&report, "without `branding.logo`"), 0);
}

#[test]
fn a_minimal_project_embeds_nothing_optional() {
    let project = Project::with_toml(&format!(
        "backend_url = \"https://example.com\"\npublic_keys = [\"{}\"]\n",
        key()
    ));
    let report = project.embed(None).unwrap();
    assert!(report.warnings.is_empty());
    assert_eq!(report.inputs, vec![project.path("launcher.toml")]);
    let text = project.generated();
    assert!(text.contains("logo: None"));
    assert!(text.contains("backlights: &[\n    ]"));
    assert!(text.contains("tray_icon_png: None"));
    assert!(text.contains("ui_font: None"));
    assert!(text.contains("mono_font: None"));
}

#[test]
fn the_build_number_is_zero_unset_and_parsed_otherwise() {
    let project = Project::full();
    project.embed(Some("1234567890123")).unwrap();
    assert!(project.generated().contains("build: 1234567890123i64"));
    project.embed(Some("-5")).unwrap();
    assert!(project.generated().contains("build: -5i64"));
    for bad in ["", "abc", "1.5", "9223372036854775808"] {
        let message = error(project.embed(Some(bad)));
        assert!(message.contains("EQUIL_BUILD"), "{message}");
    }
}

#[test]
fn a_transparent_edge_has_no_dark_fringe() {
    // A white disc-like block on a fully transparent black background.
    let source = RgbaImage::from_fn(400, 400, |x, y| {
        if (100..300).contains(&x) && (100..300).contains(&y) {
            Rgba([255, 255, 255, 255])
        } else {
            Rgba([0, 0, 0, 0])
        }
    });
    let scaled = backlight::scale(&source, 82);
    let mut partial = 0;
    for pixel in scaled.pixels() {
        if pixel[3] > 8 {
            partial += 1;
            assert!(
                pixel[0] >= 250 && pixel[1] >= 250 && pixel[2] >= 250,
                "{pixel:?}"
            );
        }
    }
    assert!(partial > 0);
    assert!(scaled.pixels().any(|p| p[3] > 0 && p[3] < 255));
}

#[test]
fn a_backlight_that_is_not_square_is_stretched_with_a_warning() {
    let project = Project::full();
    project.put(
        "branding/backlight.png",
        &png(800, 400, |_, _| Rgba([9, 9, 9, 255])),
    );
    let report = project.embed(None).unwrap();
    assert_eq!(warnings_with(&report, "not square"), 1);
    let file = project.out.path().join("backlight-48@1x.png");
    let decoded = backlight::decode(&fs::read(file).unwrap()).unwrap();
    assert_eq!(decoded.dimensions(), (82, 82));
}

#[test]
fn a_small_backlight_warns() {
    let project = Project::full();
    project.put("branding/backlight.png", &square_backlight(399));
    let report = project.embed(None).unwrap();
    assert_eq!(warnings_with(&report, "under 400x400"), 1);
    assert_eq!(warnings_with(&report, "not square"), 0);
    project.put("branding/backlight.png", &square_backlight(400));
    assert!(project.embed(None).unwrap().warnings.is_empty());
}

#[test]
fn a_backlight_without_a_logo_warns_and_is_not_embedded() {
    let toml = format!(
        "backend_url = \"https://example.com\"\npublic_keys = [\"{}\"]\n\
         [branding]\nbacklight = \"b.png\"\n",
        key()
    );
    let project = Project::with_toml(&toml);
    project.put("b.png", &square_backlight(400));
    let report = project.embed(None).unwrap();
    assert_eq!(warnings_with(&report, "without `branding.logo`"), 1);
    assert!(project.generated().contains("backlights: &[\n    ]"));
    assert!(!project.out.path().join("backlight-48@1x.png").exists());
    assert!(report.inputs.contains(&project.path("b.png")));
}

#[test]
fn unknown_keys_and_empty_public_keys_warn() {
    let project = Project::with_toml(
        "backend_url = \"https://example.com\"\nbogus = 1\n[fonts]\nbody = \"x\"\n",
    );
    let report = project.embed(None).unwrap();
    assert_eq!(warnings_with(&report, "unknown key `bogus`"), 1);
    assert_eq!(warnings_with(&report, "unknown key `fonts.body`"), 1);
    assert_eq!(warnings_with(&report, "`public_keys` is empty"), 1);
    assert_eq!(report.warnings.len(), 3);
}

#[test]
fn two_font_families_in_one_role_warn_and_the_first_wins() {
    let project = Project::full();
    project.put(
        "launcher.toml",
        format!(
            "backend_url = \"https://example.com\"\npublic_keys = [\"{}\"]\n\
             [fonts]\nui = [\"fonts/Inter-Regular.ttf\", \"fonts/JetBrainsMono-Regular.ttf\", \
             \"fonts/Inter-Light.ttf\"]\n",
            key()
        )
        .as_bytes(),
    );
    project.put(
        "fonts/Inter-Light.ttf",
        &fs::read(fonts_dir().join("Inter-Light.ttf")).unwrap(),
    );
    let report = project.embed(None).unwrap();
    assert_eq!(
        warnings_with(
            &report,
            "mixes the families \"Inter\" and \"JetBrains Mono\""
        ),
        1
    );
    let text = project.generated();
    assert!(text.contains("family: \"Inter\""));
    assert!(!text.contains("JetBrains"));
    assert!(text.contains("weight: 300"));
}

#[test]
fn font_info_reads_family_and_weight() {
    let read = |name: &str| font::read(&fs::read(fonts_dir().join(name)).unwrap()).unwrap();
    let inter = read("Inter-Regular.ttf");
    assert_eq!((inter.family.as_str(), inter.weight), ("Inter", 400));
    assert_eq!(read("Inter-SemiBold.ttf").weight, 600);
    assert_eq!(read("JetBrainsMono-Regular.ttf").family, "JetBrains Mono");
}

/// A minimal sfnt: a `name` table with the given (platform, id, text)
/// records, an optional `OS/2` table.
fn sfnt(tag: &[u8; 4], records: &[(u16, u16, Vec<u8>)], weight: Option<u16>) -> Vec<u8> {
    let mut name = Vec::new();
    let strings_at = 6 + 12 * records.len();
    for v in [0, records.len(), strings_at] {
        name.extend((v as u16).to_be_bytes());
    }
    let mut texts: Vec<u8> = Vec::new();
    for (platform, id, text) in records {
        for v in [*platform, 1, 0, *id, text.len() as u16, texts.len() as u16] {
            name.extend(v.to_be_bytes());
        }
        texts.extend(text);
    }
    name.extend(texts);
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![(*b"name", name)];
    if let Some(weight) = weight {
        let mut os2 = vec![0u8; 4];
        os2.extend(weight.to_be_bytes());
        tables.push((*b"OS/2", os2));
    }
    let mut out = tag.to_vec();
    out.extend((tables.len() as u16).to_be_bytes());
    out.extend([0u8; 6]);
    let mut offset = 12 + tables.len() * 16;
    for (name, data) in &tables {
        out.extend(name);
        out.extend([0u8; 4]);
        out.extend((offset as u32).to_be_bytes());
        out.extend((data.len() as u32).to_be_bytes());
        offset += data.len();
    }
    for (_, data) in tables {
        out.extend(data);
    }
    out
}

fn utf16be(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

#[test]
fn font_headers_and_name_records_are_understood() {
    for tag in [&[0, 1, 0, 0], b"OTTO", b"true"] {
        let bytes = sfnt(tag, &[(3, 1, utf16be("Fam"))], Some(700));
        let info = font::read(&bytes).unwrap();
        assert_eq!((info.family.as_str(), info.weight), ("Fam", 700));
    }
    // Platform 1 is read when platform 3 is absent; no OS/2 means 400.
    let info = font::read(&sfnt(b"OTTO", &[(1, 16, b"Mac".to_vec())], None)).unwrap();
    assert_eq!((info.family.as_str(), info.weight), ("Mac", 400));
    // Platform 3 wins over platform 1 of the same id.
    let records = [(1, 1, b"Mac".to_vec()), (3, 1, utf16be("Win"))];
    assert_eq!(
        font::read(&sfnt(b"OTTO", &records, None)).unwrap().family,
        "Win"
    );
    // Neither id 16 nor id 1: no family.
    let reason = font::read(&sfnt(b"OTTO", &[(3, 4, utf16be("Full"))], None)).unwrap_err();
    assert!(reason.contains("family"), "{reason}");
}

#[test]
fn font_id_16_wins_over_id_1() {
    let records = [(3, 1, utf16be("Inter Medium")), (3, 16, utf16be("Inter"))];
    let info = font::read(&sfnt(b"OTTO", &records, None)).unwrap();
    assert_eq!(info.family, "Inter");
}

#[test]
fn broken_fonts_are_errors() {
    assert!(font::read(b"").is_err());
    assert!(font::read(b"wOFF\0\0\0\0").is_err());
    assert!(font::read(b"ttcf\0\0\0\0").is_err());
    let mut cut = sfnt(b"OTTO", &[(3, 1, utf16be("Fam"))], None);
    cut.truncate(20);
    assert!(font::read(&cut).is_err());
    let no_name = [b"OTTO".as_slice(), &[0, 0, 0, 0, 0, 0, 0, 0]].concat();
    assert!(font::read(&no_name).is_err());
}

#[test]
fn svg_sizes() {
    let size = svg::size;
    assert_eq!(size(r#"<svg viewBox="0 0 24 12"/>"#), Ok((24.0, 12.0)));
    assert_eq!(size(r#"<svg viewBox="0,0,10.5,3"></svg>"#), Ok((10.5, 3.0)));
    assert_eq!(size(r#"<svg width="64" height="32px">"#), Ok((64.0, 32.0)));
    // The viewBox wins over width and height.
    assert_eq!(
        size("<svg\n width='5' height='5'\n viewBox='0 0 7 9' >"),
        Ok((7.0, 9.0))
    );
    // A quoted `>` does not end the tag.
    assert_eq!(
        size(r#"<svg title="a>b" viewBox="0 0 1 2">"#),
        Ok((1.0, 2.0))
    );
    // Comments, declarations and doctypes come before the root.
    let doctype = "<!DOCTYPE svg [ <!ENTITY a \"b\"> ]>\n<svg width=\"3\" height=\"4\"/>";
    assert_eq!(size(doctype), Ok((3.0, 4.0)));
    assert!(size(r#"<svg width="100%" height="100%"/>"#).is_err());
    assert!(size(r#"<svg width="10"/>"#).is_err());
    assert!(size(r#"<svg viewBox="0 0 0 5"/>"#).is_err());
    assert!(size(r#"<svg viewBox="0 0 5"/>"#).is_err());
    assert!(size("<html/>").is_err());
    assert!(size("").is_err());
    assert!(size("<svg").is_err());
}

#[test]
fn errors_name_the_key_or_the_path() {
    let project = Project::full();

    project.put("launcher.toml", b"project_name = \"x\"\n");
    assert!(error(project.embed(None)).contains("`backend_url`"));

    project.put("launcher.toml", b"backend_url = ");
    assert!(error(project.embed(None)).contains("invalid TOML"));

    let missing =
        Project::with_toml("backend_url = \"https://e.com\"\n[branding]\nlogo = \"nope.svg\"\n");
    let message = error(missing.embed(None));
    assert!(message.contains("nope.svg"), "{message}");

    let message = error(embed(
        &project.path("absent.toml"),
        project.out.path(),
        None,
    ));
    assert!(message.contains("absent.toml"), "{message}");
}

fn broken(toml_tail: &str, file: &str, bytes: &[u8]) -> String {
    let project = Project::with_toml(&format!(
        "backend_url = \"https://example.com\"\n{toml_tail}"
    ));
    project.put(file, bytes);
    error(project.embed(None))
}

#[test]
fn unusable_files_fail_naming_the_key_and_the_path() {
    let message = broken("[branding]\nlogo = \"l.svg\"\n", "l.svg", b"<svg/>");
    assert!(
        message.contains("`branding.logo`") && message.contains("l.svg"),
        "{message}"
    );

    let message = broken("[branding]\nlogo = \"l.svg\"\n", "l.svg", &[0xff, 0xfe]);
    assert!(
        message.contains("`branding.logo`") && message.contains("UTF-8"),
        "{message}"
    );

    let message = broken(
        "[branding]\nlogo = \"l.svg\"\nbacklight = \"b.png\"\n",
        "b.png",
        b"not a png",
    );
    // The logo is missing first.
    assert!(message.contains("l.svg"), "{message}");

    let project = Project::full();
    project.put("branding/backlight.png", b"\x89PNG garbage");
    let message = error(project.embed(None));
    assert!(
        message.contains("`branding.backlight`") && message.contains("backlight.png"),
        "{message}"
    );

    let message = broken("[branding]\ntray_icon = \"t.png\"\n", "t.png", b"GIF89a");
    assert!(
        message.contains("`branding.tray_icon`") && message.contains("PNG"),
        "{message}"
    );

    let message = broken(
        "[fonts]\nmono = [\"f.ttf\"]\n",
        "f.ttf",
        b"not a font at all",
    );
    assert!(
        message.contains("`fonts.mono[0]`") && message.contains("f.ttf"),
        "{message}"
    );
}

// APFS, the file system of macOS, refuses names that are not UTF-8 (EILSEQ),
// so such a file cannot be made there.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn a_path_that_is_not_utf8_is_an_error() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = TempDir::new().unwrap();
    let toml = dir.path().join(OsStr::from_bytes(b"bad\xff.toml"));
    fs::write(&toml, "backend_url = \"https://example.com\"\n").unwrap();
    let out = TempDir::new().unwrap();
    let message = error(embed(&toml, out.path(), None));
    assert!(message.contains("not valid UTF-8"), "{message}");
}

#[test]
fn the_generated_text_escapes_paths() {
    let parts = generate::Parts {
        toml: PathBuf::from("C:\\dir with \"quote\"\\launcher.toml"),
        build: 7,
        logo: None,
        backlights: Vec::new(),
        tray_icon: None,
        ui_font: None,
        mono_font: None,
    };
    let text = generate::generate(&parts).unwrap();
    assert!(text.contains(r#"include_str!("C:\\dir with \"quote\"\\launcher.toml")"#));
}
