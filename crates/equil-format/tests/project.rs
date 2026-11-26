// Tests unwrap and panic on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use equil_format::project::{
    BACKLIGHT_SIZES, Language, ProjectToml, ProjectTomlError, backlight_side, unknown_keys,
};
use equil_format::sign::SecretKey;

const MINIMAL: &str = "backend_url = \"https://play.example.org/api/\"\n";

/// `MINIMAL` with `extra` lines before any table, or after it when `extra`
/// opens a table.
fn with(extra: &str) -> String {
    format!("{MINIMAL}{extra}\n")
}

fn invalid_key(text: &str) -> String {
    match ProjectToml::parse(text) {
        Err(ProjectTomlError::Invalid { key, .. }) => key,
        other => panic!("expected an invalid value, got {other:?}"),
    }
}

#[test]
fn only_the_backend_url_gives_every_default() {
    let toml = ProjectToml::parse(MINIMAL).unwrap();
    assert_eq!(toml.backend_url.as_str(), "https://play.example.org/api/");
    assert_eq!(toml.project_name, "equilauncher");
    assert!(toml.public_keys.is_empty());
    assert_eq!(toml.max_accounts, 3);
    assert_eq!(toml.parallel_downloads, 10);
    assert_eq!(toml.ram_cap_gb, 16);
    assert_eq!(toml.ram_share_percent, 60);
    assert!(toml.hide_to_tray);
    assert_eq!(toml.language, None);
    assert_eq!(toml.default_language, Language::En);
    assert_eq!(toml.ui_language(), Language::En);
    assert_eq!(toml.branding.name, None);
    assert_eq!(toml.branding.logo, None);
    assert_eq!(toml.branding.backlight, None);
    assert_eq!(toml.branding.tray_icon, None);
    assert_eq!(toml.branding.gold, None);
    assert!(toml.fonts.ui.is_empty() && toml.fonts.mono.is_empty());
}

#[test]
fn a_full_file_gives_every_value() {
    let key = SecretKey::generate().unwrap().public_key();
    let text = format!(
        r##"
backend_url = "http://127.0.0.1:8080/"
project_name = "My.Project_1-x"
public_keys = ["{key}"]
max_accounts = 5
parallel_downloads = 32
ram_cap_gb = 32
ram_share_percent = 75
hide_to_tray = false
language = "ru"
default_language = "ru"

[branding]
name = "My Project"
gold = "#3366CC"
logo = "branding/logo.svg"
backlight = "branding/glow.png"
tray_icon = "branding/tray.png"

[fonts]
ui = "fonts/Ui.ttf"
mono = ["fonts/Mono-Regular.ttf", "fonts/Mono-Bold.otf"]
"##
    );
    let toml = ProjectToml::parse(&text).unwrap();
    assert_eq!(toml.backend_url.as_str(), "http://127.0.0.1:8080/");
    assert_eq!(toml.project_name, "My.Project_1-x");
    assert_eq!(toml.public_keys, [key]);
    assert_eq!(toml.max_accounts, 5);
    assert_eq!(toml.parallel_downloads, 32);
    assert_eq!(toml.ram_cap_gb, 32);
    assert_eq!(toml.ram_share_percent, 75);
    assert!(!toml.hide_to_tray);
    assert_eq!(toml.language, Some(Language::Ru));
    assert_eq!(toml.default_language, Language::Ru);
    assert_eq!(toml.branding.name.as_deref(), Some("My Project"));
    assert_eq!(toml.branding.gold, Some([0x33, 0x66, 0xcc]));
    assert_eq!(toml.branding.logo.as_deref(), Some("branding/logo.svg"));
    assert_eq!(
        toml.branding.backlight.as_deref(),
        Some("branding/glow.png")
    );
    assert_eq!(
        toml.branding.tray_icon.as_deref(),
        Some("branding/tray.png")
    );
    assert_eq!(toml.fonts.ui, ["fonts/Ui.ttf"]);
    assert_eq!(
        toml.fonts.mono,
        ["fonts/Mono-Regular.ttf", "fonts/Mono-Bold.otf"]
    );
}

#[test]
fn each_bad_value_fails_naming_its_key() {
    let cases: &[(&str, &str)] = &[
        ("", "backend_url"),
        ("backend_url = 5", "backend_url"),
        ("backend_url = \"not a url\"", "backend_url"),
        ("backend_url = \"ftp://example.org/\"", "backend_url"),
        ("backend_url = \"file:///etc/\"", "backend_url"),
    ];
    for (text, key) in cases {
        assert_eq!(&invalid_key(text), key, "{text}");
    }

    let cases: &[(&str, &str)] = &[
        ("project_name = \"\"", "project_name"),
        ("project_name = \".hidden\"", "project_name"),
        ("project_name = \"a/b\"", "project_name"),
        ("project_name = \"has space\"", "project_name"),
        (
            "project_name = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"",
            "project_name",
        ),
        ("project_name = 7", "project_name"),
        ("public_keys = \"abc\"", "public_keys"),
        ("public_keys = [\"AAAA\"]", "public_keys[0]"),
        ("public_keys = [3]", "public_keys[0]"),
        ("max_accounts = 0", "max_accounts"),
        ("max_accounts = -1", "max_accounts"),
        ("max_accounts = \"3\"", "max_accounts"),
        ("parallel_downloads = 0", "parallel_downloads"),
        ("ram_cap_gb = 0", "ram_cap_gb"),
        ("ram_cap_gb = 4194304", "ram_cap_gb"),
        ("ram_share_percent = 0", "ram_share_percent"),
        ("ram_share_percent = 101", "ram_share_percent"),
        ("hide_to_tray = \"yes\"", "hide_to_tray"),
        ("language = \"de\"", "language"),
        ("language = 1", "language"),
        ("default_language = \"fr\"", "default_language"),
        ("branding = 1", "branding"),
        ("[branding]\nname = 1", "branding.name"),
        ("[branding]\ngold = \"f0bb3b\"", "branding.gold"),
        ("[branding]\ngold = \"#f0bb3\"", "branding.gold"),
        ("[branding]\ngold = \"#f0bb3g\"", "branding.gold"),
        ("[branding]\ngold = 0", "branding.gold"),
        ("[branding]\nlogo = \"\"", "branding.logo"),
        ("[branding]\nbacklight = \"\"", "branding.backlight"),
        ("[branding]\ntray_icon = \"\"", "branding.tray_icon"),
        ("[fonts]\nui = \"\"", "fonts.ui"),
        ("[fonts]\nmono = [\"a.ttf\", \"\"]", "fonts.mono[1]"),
        ("[fonts]\nmono = [1]", "fonts.mono[0]"),
        ("[fonts]\nui = 1", "fonts.ui"),
        ("fonts = []", "fonts"),
    ];
    for (extra, key) in cases {
        // Tables after the plain keys, so a key never lands inside a table.
        assert_eq!(&invalid_key(&with(extra)), key, "{extra}");
    }
}

#[test]
fn the_edges_of_the_counts_are_accepted() {
    let text =
        with("max_accounts = 1\nparallel_downloads = 1\nram_cap_gb = 1\nram_share_percent = 1");
    let toml = ProjectToml::parse(&text).unwrap();
    assert_eq!((toml.max_accounts, toml.parallel_downloads), (1, 1));
    assert_eq!((toml.ram_cap_gb, toml.ram_share_percent), (1, 1));
    let toml = ProjectToml::parse(&with("ram_share_percent = 100\nram_cap_gb = 4194303")).unwrap();
    assert_eq!((toml.ram_share_percent, toml.ram_cap_gb), (100, 4_194_303));
}

#[test]
fn a_syntax_error_is_reported_as_such() {
    assert!(matches!(
        ProjectToml::parse("backend_url = "),
        Err(ProjectTomlError::Syntax(_))
    ));
}

#[test]
fn fonts_are_a_string_or_an_array() {
    let one = ProjectToml::parse(&with("[fonts]\nui = \"a.ttf\"\nmono = \"b.otf\"")).unwrap();
    assert_eq!(one.fonts.ui, ["a.ttf"]);
    assert_eq!(one.fonts.mono, ["b.otf"]);
    let many =
        ProjectToml::parse(&with("[fonts]\nui = [\"a.ttf\", \"c.ttf\"]\nmono = []")).unwrap();
    assert_eq!(many.fonts.ui, ["a.ttf", "c.ttf"]);
    assert!(many.fonts.mono.is_empty());
}

#[test]
fn unknown_keys_are_listed_dotted() {
    let text = with(
        "colour = 1\nhide_to_tray = true\n[branding]\nname = \"x\"\nlogoo = 2\n[fonts]\nbody = \"a.ttf\"\n[extra]\nk = 1",
    );
    let mut keys = unknown_keys(&text);
    keys.sort();
    assert_eq!(keys, ["branding.logoo", "colour", "extra", "fonts.body"]);
    // Parsing still succeeds: unknown keys are only a build warning.
    assert!(ProjectToml::parse(&text).is_ok());
    assert!(unknown_keys(MINIMAL).is_empty());
    // A file that does not parse has nothing to list.
    assert!(unknown_keys("backend_url = ").is_empty());
}

#[test]
fn the_ui_language_is_the_language_else_the_default() {
    let cases = [
        ("", Language::En),
        ("default_language = \"ru\"", Language::Ru),
        ("language = \"ru\"", Language::Ru),
        ("language = \"en\"\ndefault_language = \"ru\"", Language::En),
        ("language = \"ru\"\ndefault_language = \"en\"", Language::Ru),
    ];
    for (extra, expected) in cases {
        let toml = ProjectToml::parse(&with(extra)).unwrap();
        assert_eq!(toml.ui_language(), expected, "{extra}");
    }
}

#[test]
fn the_backlight_sizes_follow_the_logo_height() {
    assert_eq!(
        BACKLIGHT_SIZES,
        [(48, 1), (48, 2), (100, 1), (100, 2), (116, 1), (116, 2)]
    );
    assert_eq!(backlight_side(48, 1), 82);
    assert_eq!(backlight_side(48, 2), 164);
    assert_eq!(backlight_side(100, 1), 170);
    assert_eq!(backlight_side(100, 2), 340);
    assert_eq!(backlight_side(116, 1), 197);
    assert_eq!(backlight_side(116, 2), 394);
}
