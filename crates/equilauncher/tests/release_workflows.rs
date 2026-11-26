//! The release workflows of the launcher template must build and publish
//! FreeBSD and verify the macOS signatures. They cannot run here, so the
//! tests read their structure.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Command;

use serde_json::Value;

const WORKFLOWS: [&str; 2] = [
    "templates/launcher/.github/workflows/release.yml",
    "templates/launcher/.gitea/workflows/release.yml",
];

/// Parses a workflow into JSON with ruby; `relative` is from the repository root.
fn workflow(relative: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(relative);
    let output = Command::new("ruby")
        .args([
            "-ryaml",
            "-rjson",
            "-e",
            "puts JSON.generate(YAML.load_file(ARGV[0]))",
        ])
        .arg(path)
        .output()
        .unwrap(); // ruby is needed to parse the workflows
    assert!(
        output.status.success(),
        "{relative}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn runs(job: &Value) -> Vec<&str> {
    job["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["run"].as_str())
        .collect()
}

#[test]
fn freebsd_is_built_in_its_own_job() {
    for file in WORKFLOWS {
        let wf = workflow(file);
        let job = &wf["jobs"]["build-freebsd"];
        assert_eq!(job["name"], "build (bsd-x86_64)", "{file}");
        let uploads = job["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["with"]["name"] == "release-bsd-x86_64");
        assert!(uploads, "{file}");
    }

    let github = workflow(WORKFLOWS[0]);
    let vm = github["jobs"]["build-freebsd"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["uses"] == "vmactions/freebsd-vm@v1")
        .unwrap();
    assert_eq!(vm["with"]["release"], "14.3");
    assert_eq!(
        vm["with"]["envs"],
        "EQUIL_BUILD LAUNCHER_BIN PRESTARTER_BIN"
    );

    let gitea = workflow(WORKFLOWS[1]);
    assert_eq!(gitea["jobs"]["build-freebsd"]["runs-on"], "freebsd");
}

#[test]
fn publish_waits_for_freebsd_and_passes_all_sixteen_artifacts() {
    for file in WORKFLOWS {
        let wf = workflow(file);
        let publish = &wf["jobs"]["publish"];
        let needs: Vec<&str> = publish["needs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert!(needs.contains(&"build"), "{file}");
        assert!(needs.contains(&"build-freebsd"), "{file}");

        let script = runs(publish).join("\n");
        assert_eq!(script.matches("--artifact ").count(), 16, "{file}");
        for kind in ["launcher:bsd:x86_64=", "prestarter:bsd:x86_64="] {
            assert!(script.contains(kind), "{file}: {kind}");
        }
        assert!(script.contains("downloads/$p-bsd-x86_64"), "{file}");
    }
}

#[test]
fn macos_signatures_are_verified_after_signing() {
    for file in WORKFLOWS {
        let wf = workflow(file);
        let steps = wf["jobs"]["build"]["steps"].as_array().unwrap();
        let position = |name: &str| steps.iter().position(|s| s["name"] == name).unwrap();
        let check = position("Check the code signatures");
        assert!(check > position("Sign with codesign"), "{file}");
        assert!(check > position("Notarize the prestarter app"), "{file}");
        let script = steps[check]["run"].as_str().unwrap();
        assert!(script.contains("codesign --verify --strict"), "{file}");
        let condition = steps[check]["if"].as_str().unwrap();
        assert!(condition.contains("matrix.arch == 'arm64'"), "{file}");
    }
}

#[test]
fn ci_workflow_checks_freebsd() {
    let wf = workflow(".github/workflows/ci.yml");
    let job = &wf["jobs"]["freebsd"];
    assert_eq!(job["name"], "checks (freebsd)");
    assert_eq!(job["env"]["EQUIL_TEST_OS_SECRET_STORE"], "file");
}
