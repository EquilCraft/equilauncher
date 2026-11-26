// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]
// Own test binary: it changes the process environment, which no other test
// may observe.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use equil_core::prestarter::start_prestarter;
use equil_format::install::{APPIMAGE_ENV, InstallRecord, PrestarterLocation, RECORD_FILE};
use equil_format::release::ArtifactKind;

#[test]
fn the_prestarter_does_not_see_the_appimage_environment() {
    let tmp = tempfile::tempdir().unwrap();
    let install = tmp.path().join("launcher");
    fs::create_dir_all(&install).unwrap();
    let target = tmp.path().join("prestarter");
    let out = install.join("env.txt");
    let script = format!(
        "#!/bin/sh\nenv > '{}.tmp'\nmv '{0}.tmp' '{0}'\n",
        out.display()
    );
    fs::write(&target, script).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
    let mut record = InstallRecord::new();
    record.prestarter = Some(PrestarterLocation {
        path: target.to_str().unwrap().to_owned(),
        kind: ArtifactKind::Prestarter,
    });
    fs::write(install.join(RECORD_FILE), record.to_json()).unwrap();

    for name in APPIMAGE_ENV {
        // SAFETY: this is the only test of the binary and it sets the
        // variables before any thread of its own exists.
        unsafe { std::env::set_var(name, "/tmp/launcher.AppImage") };
    }
    start_prestarter(&install, false).unwrap();

    let mut env = None;
    for _ in 0..200 {
        if let Ok(text) = fs::read_to_string(&out) {
            env = Some(text);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let env = env.expect("the stub prestarter did not run");
    // The stub did run with the rest of the environment.
    assert!(env.lines().any(|line| line.starts_with("PATH=")), "{env}");
    for name in APPIMAGE_ENV {
        let prefix = format!("{name}=");
        assert!(
            !env.lines().any(|line| line.starts_with(&prefix)),
            "{name} leaked: {env}"
        );
    }
}
