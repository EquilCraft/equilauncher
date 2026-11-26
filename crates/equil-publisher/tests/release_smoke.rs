//! The release smoke script, run on the publisher this package builds. It
//! needs `curl`.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used)]
#![cfg(unix)]

use std::path::Path;
use std::process::Command;

#[test]
fn the_smoke_script_passes_on_the_built_publisher() {
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/scripts/release-smoke.sh");
    let output = Command::new("sh")
        .arg(script)
        .arg(env!("CARGO_BIN_EXE_equil-publisher"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "smoke: ok\n");
}
