//! Checks that the product has one version: every crate inherits the
//! workspace version, the prestarter (a workspace of its own) states the same
//! one, CHANGELOG.md has a dated section for it, and README.md states it.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;

/// The repository root: two levels above this crate.
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn read_toml(path: &PathBuf) -> toml::Table {
    fs::read_to_string(path).unwrap().parse().unwrap()
}

/// True when `text` has a line `## [<version>] - YYYY-MM-DD` with digits in the
/// date. A prefix of another version (`1.0` of `1.0.0`) does not match.
fn has_dated_section(text: &str, version: &str) -> bool {
    let heading = format!("## [{version}] - ");
    text.lines().any(|line| {
        line.strip_prefix(&heading)
            .is_some_and(|date| is_iso_date(date.trim_end()))
    })
}

/// True when `text` has a line that starts with `Version <version>.` (the
/// status line of README.md) and goes on with a space or ends there. Another
/// version or a prefix of it does not match.
fn has_version_line(text: &str, version: &str) -> bool {
    let start = format!("Version {version}.");
    text.lines().any(|line| {
        line.strip_prefix(&start)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
    })
}

fn is_iso_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
}

#[test]
fn every_crate_inherits_the_workspace_version() {
    let crates = root().join("crates");
    let mut checked = 0;
    for entry in fs::read_dir(&crates).unwrap() {
        let manifest = entry.unwrap().path().join("Cargo.toml");
        if !manifest.is_file() {
            continue;
        }
        let doc = read_toml(&manifest);
        let inherits = doc
            .get("package")
            .and_then(|p| p.get("version"))
            .and_then(|v| v.get("workspace"))
            .and_then(toml::Value::as_bool);
        assert_eq!(
            inherits,
            Some(true),
            "{} must have `version.workspace = true`",
            manifest.display()
        );
        checked += 1;
    }
    assert!(checked > 0, "no crates found in {}", crates.display());
}

#[test]
fn the_prestarter_has_the_same_version() {
    let doc = read_toml(&root().join("prestarter/Cargo.toml"));
    let version = doc["package"]["version"].as_str().unwrap();
    assert_eq!(version, env!("CARGO_PKG_VERSION"));
}

#[test]
fn the_changelog_has_a_dated_section_for_this_version() {
    let text = fs::read_to_string(root().join("CHANGELOG.md")).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        has_dated_section(&text, version),
        "CHANGELOG.md needs a line `## [{version}] - YYYY-MM-DD`"
    );
}

#[test]
fn the_readme_states_this_version() {
    let text = fs::read_to_string(root().join("README.md")).unwrap();
    let version = env!("CARGO_PKG_VERSION");
    assert!(
        has_version_line(&text, version),
        "README.md needs a line `Version {version}.`"
    );
}

#[test]
fn a_wrong_readme_version_fails() {
    assert!(has_version_line("## Status\n\nVersion 1.0.0.\n", "1.0.0"));
    assert!(!has_version_line("Version 1.0.1.\n", "1.0.0"));
    assert!(!has_version_line("Version 1.0.\n", "1.0.0"));
    assert!(!has_version_line("Version 1.0.0.\n", "1.0"));
    assert!(!has_version_line("Version 1.0.0, see below.\n", "1.0.0"));
    assert!(has_version_line("Version 1.0.0. More text.\n", "1.0.0"));
}

#[test]
fn a_section_without_a_date_fails() {
    assert!(!has_dated_section("## [1.0.0]\n", "1.0.0"));
    assert!(!has_dated_section("## [1.0.0] - soon\n", "1.0.0"));
    assert!(!has_dated_section("## [1.0.0] - 2026-1-26\n", "1.0.0"));
}

#[test]
fn another_version_fails() {
    assert!(!has_dated_section("## [1.0.1] - 2026-11-26\n", "1.0.0"));
}

#[test]
fn a_prefix_version_fails() {
    assert!(!has_dated_section("## [1.0] - 2026-11-26\n", "1.0.0"));
    assert!(!has_dated_section("## [1.0.0] - 2026-11-26\n", "1.0"));
    assert!(has_dated_section(
        "# Changelog\n\n## [1.0.0] - 2026-11-26\n",
        "1.0.0"
    ));
}
