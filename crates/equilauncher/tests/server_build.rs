//! The server build of the launcher template (`server/build.sh`) must make
//! the release that the workflows make: the same platforms, binaries, bundle
//! identifier and artifact kinds. The precompiled Windows shaders of
//! `cross/gpui-windows` must come from the gpui_windows of the pinned Zed rev.
//! The scripts need their toolchains, so the tests read them.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::{Path, PathBuf};

const BUILD: &str = "templates/launcher/server/build.sh";
const WORKFLOWS: [&str; 2] = [
    "templates/launcher/.github/workflows/release.yml",
    "templates/launcher/.gitea/workflows/release.yml",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(root().join(relative)).unwrap()
}

/// The value of the first line `<prefix><value>`, trimmed.
fn value<'a>(text: &'a str, prefix: &str) -> &'a str {
    text.lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("no line starts with {prefix:?}"))
        .trim()
}

#[test]
fn the_server_build_names_the_binaries_like_the_workflows() {
    let script = read(BUILD);
    for file in WORKFLOWS {
        let workflow = read(file);
        for name in ["LAUNCHER_BIN", "PRESTARTER_BIN", "BUNDLE_ID"] {
            assert_eq!(
                value(&script, &format!("{name}=")),
                value(&workflow, &format!("  {name}: ")),
                "{file}: {name}"
            );
        }
    }
}

#[test]
fn the_server_build_covers_the_six_platforms_and_four_kinds() {
    let script = read(BUILD);
    assert_eq!(
        value(&script, "PLATFORMS="),
        "\"linux-x86_64 linux-arm64 windows-x86_64 bsd-x86_64 macos-arm64 macos-x86_64\""
    );
    for kind in [
        "kind=launcher ",
        "kind=launcher_appimage ",
        "kind=prestarter ",
        "kind=prestarter_appimage ",
    ] {
        assert!(script.contains(kind), "{kind}");
    }
}

/// Runs a command in the repository root and returns its stdout.
#[cfg(target_os = "linux")]
fn output(program: &str, args: &[&str], dir: &Path) -> String {
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

// After a bump of the Zed rev, `cross/gpui-windows/shaders.sh generate` makes
// the shaders again; until then, server builds for Windows stop.
#[cfg(target_os = "linux")]
#[test]
fn the_windows_shaders_come_from_the_pinned_gpui_windows() {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    // gpui_windows lives in the same checkout of Zed as gpui; the metadata of
    // the host has gpui without fetching anything.
    let metadata = output(
        &cargo,
        &[
            "metadata",
            "--offline",
            "--format-version",
            "1",
            "--filter-platform",
            "x86_64-unknown-linux-gnu",
        ],
        &root(),
    );
    let metadata: serde_json::Value = serde_json::from_str(&metadata).unwrap();
    let gpui = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "gpui")
        .unwrap();
    let gpui_windows = Path::new(gpui["manifest_path"].as_str().unwrap())
        .parent()
        .unwrap()
        .join("../gpui_windows");

    let actual = output(
        "sh",
        &["-c", "sha256sum build.rs src/*.hlsl"],
        &gpui_windows,
    );
    let expected: String = read("cross/gpui-windows/sources.sha256")
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(actual, expected);
}
