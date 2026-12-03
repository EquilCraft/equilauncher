//! The release workflows of the launcher template must build and publish
//! FreeBSD, verify the macOS signatures, check out a private `equilauncher`
//! with an optional deploy key, publish only with a storage and list the
//! release files for a server that publishes a run itself. This repository's
//! own `.github/workflows/release.yml` must pin its builds to the lock files
//! and make a release only on a tag push. Windows builds of both link the C
//! runtime statically. None of them can run here, so the tests read their
//! structure.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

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
    assert_eq!(vm["with"]["release"], "14.5");
    assert_eq!(
        vm["with"]["envs"],
        "EQUIL_BUILD LAUNCHER_BIN PRESTARTER_BIN"
    );

    let gitea = workflow(WORKFLOWS[1]);
    assert_eq!(gitea["jobs"]["build-freebsd"]["runs-on"], "freebsd");
}

/// The step of `job` with this name.
fn step<'a>(job: &'a Value, name: &str) -> &'a Value {
    job["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap_or_else(|| panic!("no step {name:?}"))
}

/// The lines of the here-document that a script writes to artifacts.txt.
fn artifact_lines(script: &str) -> Vec<&str> {
    script
        .lines()
        .skip_while(|line| !line.starts_with("cat > artifacts.txt <<EOF"))
        .skip(1)
        .take_while(|line| *line != "EOF")
        .collect()
}

#[test]
fn publish_waits_for_freebsd_and_lists_all_sixteen_artifacts() {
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

        // artifacts.txt is a contract with servers that publish a run
        // themselves: one `--artifact` value per line, its path within the
        // folder `release-<os>-<arch>` of the workflow artifact.
        let lines = artifact_lines(
            step(publish, "List the release files")["run"]
                .as_str()
                .unwrap(),
        );
        assert_eq!(lines.len(), 16, "{file}");
        for line in &lines {
            let (spec, path) = line.split_once('=').unwrap();
            let [kind, os, arch] = spec.split(':').collect::<Vec<_>>()[..] else {
                panic!("{file}: {line}");
            };
            let exe = if os == "windows" { ".exe" } else { "" };
            let name = match kind {
                "launcher" => format!("$l{exe}"),
                "prestarter" => format!("$p{exe}"),
                "launcher_appimage" => "$l.AppImage".to_owned(),
                "prestarter_appimage" => "$p.AppImage".to_owned(),
                _ => panic!("{file}: {line}"),
            };
            assert_eq!(path, format!("release-{os}-{arch}/{name}"), "{file}");
        }
        for line in [
            "launcher:bsd:x86_64=release-bsd-x86_64/$l",
            "prestarter:bsd:x86_64=release-bsd-x86_64/$p",
        ] {
            assert!(lines.contains(&line), "{file}: {line}");
        }

        // The publisher takes exactly those lines, in the folder of the
        // download.
        let publish_step = step(publish, "Publish the release");
        let script = publish_step["run"].as_str().unwrap();
        assert!(script.contains("done < artifacts.txt"), "{file}");
        assert!(
            script.contains(r#"args+=(--artifact "${line%%=*}=artifacts/${line#*=}")"#),
            "{file}"
        );
        assert_eq!(script.matches("--artifact").count(), 1, "{file}");
        let downloads = step(publish, "Collect the prestarter downloads")["run"]
            .as_str()
            .unwrap();
        assert!(downloads.contains("downloads/$p-bsd-x86_64"), "{file}");
    }
}

/// Without the variable `EQUIL_STORAGE` the workflow builds and uploads, but
/// publishes nothing: the steps that need the repository, the publisher or
/// the keys run only with it, and the artifacts go up in every run.
#[test]
fn publish_runs_only_with_a_storage_and_the_artifacts_always_go_up() {
    let only_with_storage = [
        "Check out the submodules",
        "Install rustup",
        "Install toolchain from rust-toolchain.toml",
        "Install the publisher",
        "Publish the release",
    ];
    for file in WORKFLOWS {
        let wf = workflow(file);
        let publish = &wf["jobs"]["publish"];
        assert_eq!(
            publish["env"]["EQUIL_STORAGE"], "${{ vars.EQUIL_STORAGE }}",
            "{file}"
        );
        let mut uploads = Vec::new();
        for s in publish["steps"].as_array().unwrap() {
            let uses = s["uses"].as_str().unwrap_or("");
            let needs_storage = uses.starts_with("actions/checkout@")
                || only_with_storage.iter().any(|name| s["name"] == *name);
            if needs_storage {
                assert_eq!(s["if"], "env.EQUIL_STORAGE != ''", "{file}: {s}");
            } else {
                assert!(s.get("if").is_none(), "{file}: {s}");
            }
            if uses.starts_with("actions/upload-artifact@") {
                uploads.push((
                    s["with"]["name"].as_str().unwrap(),
                    s["with"]["path"].as_str().unwrap(),
                ));
            }
        }
        assert_eq!(
            uploads,
            [
                ("prestarter-downloads", "downloads/"),
                ("release-artifacts", "artifacts.txt")
            ],
            "{file}"
        );
    }
}

/// Every job that needs `equilauncher/` checks the submodules out itself,
/// over SSH with the optional deploy key when the submodule is private;
/// actions/checkout would use the workflow token, which cannot read it.
#[test]
fn submodules_are_checked_out_with_the_optional_deploy_key() {
    for file in WORKFLOWS {
        let wf = workflow(file);
        for job in ["build", "build-freebsd", "publish"] {
            let steps = wf["jobs"][job]["steps"].as_array().unwrap();
            assert!(
                steps[0]["uses"]
                    .as_str()
                    .unwrap()
                    .starts_with("actions/checkout@"),
                "{file}: {job}"
            );
            assert!(
                steps[0]["with"].get("submodules").is_none(),
                "{file}: {job}"
            );
            let submodules = &steps[1];
            assert_eq!(
                submodules["name"], "Check out the submodules",
                "{file}: {job}"
            );
            assert_eq!(
                submodules["env"]["EQUILAUNCHER_SSH_KEY"], "${{ secrets.EQUILAUNCHER_SSH_KEY }}",
                "{file}: {job}"
            );
            let script = submodules["run"].as_str().unwrap();
            assert!(
                script.contains("git submodule update --init --recursive"),
                "{file}: {job}"
            );
            assert!(script.contains("GIT_SSH_COMMAND="), "{file}: {job}");
            assert!(
                script.contains("trap 'rm -rf \"$ssh_dir\"' EXIT"),
                "{file}: {job}"
            );
        }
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

const RELEASE: &str = ".github/workflows/release.yml";

/// The text of a file with `\n` line ends; `relative` is from the repository
/// root. Git on Windows may check text files out with `\r\n`.
fn text(relative: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(relative),
    )
    .unwrap()
    .replace("\r\n", "\n")
}

/// The Windows programs link the C runtime statically, so they start without
/// the Visual C++ Redistributable: `.cargo/config.toml` of the repository and
/// of the launcher template says so for both workspaces of each. `RUSTFLAGS`
/// and `CARGO_ENCODED_RUSTFLAGS` would replace those flags, so no release
/// workflow sets rustflags at all.
#[test]
fn windows_builds_link_the_c_runtime_statically() {
    for config in [
        ".cargo/config.toml",
        "templates/launcher/.cargo/config.toml",
    ] {
        let config_text = text(config);
        let (_, section) = config_text
            .split_once("[target.x86_64-pc-windows-msvc]\n")
            .unwrap();
        assert_eq!(
            section.lines().next(),
            Some(r#"rustflags = ["-C", "target-feature=+crt-static"]"#),
            "{config}"
        );
    }
    for file in WORKFLOWS.into_iter().chain([RELEASE]) {
        assert!(!text(file).contains("RUSTFLAGS"), "{file}");
    }
}

/// Every script of a job: its `run` steps and the `run` of a VM action.
fn scripts(job: &Value) -> String {
    job["steps"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| [s["run"].as_str(), s["with"]["run"].as_str()])
        .flatten()
        .collect::<Vec<_>>()
        .join("\n")
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect()
}

#[test]
fn release_runs_on_version_tags_and_by_hand() {
    let wf = workflow(RELEASE);
    // Ruby reads the key `on` as the boolean `true`.
    let on = &wf["true"];
    assert_eq!(strings(&on["push"]["tags"]), ["v*"]);
    assert!(on["push"].get("branches").is_none());
    assert!(on.get("workflow_dispatch").is_some());
    assert!(on.get("pull_request").is_none());
}

#[test]
fn only_the_release_job_may_write() {
    let wf = workflow(RELEASE);
    assert_eq!(wf["permissions"], serde_json::json!({"contents": "read"}));
    for (name, job) in wf["jobs"].as_object().unwrap() {
        if name == "release" {
            assert_eq!(job["permissions"], serde_json::json!({"contents": "write"}));
        } else {
            assert!(job.get("permissions").is_none(), "{name}");
        }
    }
}

#[test]
fn release_builds_the_five_targets_and_freebsd() {
    let wf = workflow(RELEASE);
    let build = &wf["jobs"]["build"];
    assert_eq!(build["name"], "build (${{ matrix.os }}-${{ matrix.arch }})");
    let mut targets: Vec<&str> = build["strategy"]["matrix"]["include"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["target"].as_str().unwrap())
        .collect();
    targets.sort_unstable();
    assert_eq!(
        targets,
        [
            "aarch64-apple-darwin",
            "aarch64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "x86_64-pc-windows-msvc",
            "x86_64-unknown-linux-gnu",
        ]
    );
    assert_eq!(wf["jobs"]["build-freebsd"]["name"], "build (bsd-x86_64)");

    let uploads = wf["jobs"]["build"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["with"]["name"] == "release-${{ matrix.os }}-${{ matrix.arch }}");
    assert!(uploads);
    let uploads = wf["jobs"]["build-freebsd"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["with"]["name"] == "release-bsd-x86_64");
    assert!(uploads);

    for job in ["build", "build-freebsd"] {
        let script = scripts(&wf["jobs"][job]);
        assert!(script.contains("cargo build --release"), "{job}: {script}");
        assert!(
            script.contains("-p equil-publisher -p equilauncher"),
            "{job}"
        );
        assert!(script.contains("release-smoke.sh"), "{job}");
        assert!(script.contains("release-package.sh"), "{job}");
        // The lock files are tracked: a build must not change them.
        let builds: Vec<&str> = script
            .lines()
            .filter(|line| line.contains("cargo build"))
            .collect();
        assert!(!builds.is_empty(), "{job}");
        for line in builds {
            assert!(line.contains(" --locked "), "{job}: {line}");
        }
    }
    let freebsd = wf["jobs"]["build-freebsd"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["uses"] == "vmactions/freebsd-vm@v1")
        .unwrap();
    assert_eq!(freebsd["with"]["release"], "14.5");
    assert_eq!(freebsd["with"]["envs"], "VERSION");
}

#[test]
fn version_job_compares_the_tag_and_reads_the_notes() {
    let wf = workflow(RELEASE);
    let job = &wf["jobs"]["version"];
    assert_eq!(
        job["outputs"]["version"],
        "${{ steps.version.outputs.version }}"
    );
    let script = scripts(job);
    assert!(script.contains("release-version.sh"));
    assert!(script.contains("GITHUB_REF_NAME"));
    assert!(script.contains("release-notes.sh"));
}

#[test]
fn release_job_makes_a_draft_with_the_templates() {
    let wf = workflow(RELEASE);
    let job = &wf["jobs"]["release"];
    let mut needs = strings(&job["needs"]);
    needs.sort_unstable();
    assert_eq!(needs, ["build", "build-freebsd", "version"]);
    // A manual run is a dry run, also when it is started on a tag.
    assert_eq!(
        job["if"],
        "github.event_name == 'push' && github.ref_type == 'tag'"
    );
    let script = scripts(job);
    for text in [
        "gh release create",
        "--draft",
        "--notes-file",
        "equilauncher-launcher-template",
        "equilauncher-client-template",
    ] {
        assert!(script.contains(text), "{text}");
    }
}

/// The release scripts, run in temporary directories.
#[cfg(unix)]
mod scripts_run {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output};

    use tempfile::TempDir;

    fn script(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.github/scripts")
            .join(name)
    }

    fn run(name: &str, args: &[&Path]) -> Output {
        Command::new("sh")
            .arg(script(name))
            .args(args)
            .output()
            .unwrap()
    }

    fn stdout(output: &Output) -> String {
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn stderr(output: &Output) -> String {
        String::from_utf8_lossy(&output.stderr).into_owned()
    }

    fn write(dir: &TempDir, name: &str, content: &str) -> PathBuf {
        let path = dir.path().join(name);
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn version_is_the_workspace_version() {
        let output = run("release-version.sh", &[]);
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(stdout(&output), format!("{}\n", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn version_reads_only_the_workspace_package() {
        let dir = tempfile::tempdir().unwrap();
        let toml = write(
            &dir,
            "Cargo.toml",
            "[package]\nversion = \"0.0.1\"\n\n[workspace.package]\nedition = \"2024\"\nversion = \"2.3.4\"\n\n[workspace.dependencies]\nversion = \"9\"\n",
        );
        let output = run("release-version.sh", &[&toml]);
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(stdout(&output), "2.3.4\n");
    }

    #[test]
    fn version_fails_without_a_workspace_package() {
        let dir = tempfile::tempdir().unwrap();
        let toml = write(&dir, "Cargo.toml", "[package]\nversion = \"3.0.0\"\n");
        let output = run("release-version.sh", &[&toml]);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("[workspace.package]"));
        assert_eq!(stdout(&output), "");
    }

    #[test]
    fn notes_of_the_real_changelog_have_the_added_section() {
        let output = run("release-notes.sh", &[Path::new(env!("CARGO_PKG_VERSION"))]);
        assert!(output.status.success(), "{}", stderr(&output));
        let notes = stdout(&output);
        assert!(!notes.trim().is_empty());
        assert!(notes.contains("### Added"), "{notes}");
    }

    const CHANGELOG: &str = "# Changelog\n\nKeep a Changelog.\n\n\
        ## [1.2.0] - 2026-03-01\n\n### Added\n\n- newest\n\n\
        ## [1.0.0] - 2026-02-01\n\n### Added\n\n- a first line\n- a second line\n\n\
        ### Known limitations\n\n- none\n\n\n\
        ## [1.0.01] - 2026-01-02\n\n- decoy\n\n\
        ## [1.0.0-rc.1] - 2026-01-01\n\n- candidate\n\n\
        ## [0.9.0] - 2025-12-01\n\n";

    fn notes(version: &str, changelog: &str) -> Output {
        let dir = tempfile::tempdir().unwrap();
        let file = write(&dir, "CHANGELOG.md", changelog);
        run("release-notes.sh", &[Path::new(version), &file])
    }

    #[test]
    fn notes_pick_a_middle_section_and_stop_at_the_next_one() {
        let output = notes("1.0.0", CHANGELOG);
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(
            stdout(&output),
            "### Added\n\n- a first line\n- a second line\n\n### Known limitations\n\n- none\n"
        );
    }

    #[test]
    fn notes_run_to_the_end_of_the_file() {
        let output = notes("1.2.0", "## [1.2.0] - x\n\nonly\n");
        assert!(output.status.success());
        assert_eq!(stdout(&output), "only\n");
    }

    #[test]
    fn notes_fail_for_a_missing_section() {
        let output = notes("2.0.0", CHANGELOG);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("2.0.0"));
        assert_eq!(stdout(&output), "");
    }

    #[test]
    fn notes_fail_for_an_empty_section() {
        let output = notes("0.9.0", CHANGELOG);
        assert_eq!(output.status.code(), Some(1));
        assert!(stderr(&output).contains("empty"));
    }

    #[test]
    fn notes_never_match_a_longer_version() {
        let only_longer = "## [1.0.01] - x\n\n- a\n\n## [1.0.0-rc.1] - y\n\n- b\n";
        let output = notes("1.0.0", only_longer);
        assert_eq!(output.status.code(), Some(1));
        let output = notes("1.0", only_longer);
        assert_eq!(output.status.code(), Some(1));
        let output = notes("1.0.0-rc.1", only_longer);
        assert_eq!(stdout(&output), "- b\n");
    }

    /// A bin dir with the two release binaries, and an empty output dir.
    fn package_dirs(exe: &str) -> (TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        for name in ["equil-publisher", "equilauncher"] {
            let path = bin.join(format!("{name}{exe}"));
            fs::write(&path, format!("{name} v1")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let out = dir.path().join("out");
        (dir, bin, out)
    }

    fn package(os: &str, bin: &Path, out: &Path) -> Output {
        run(
            "release-package.sh",
            &[
                Path::new("1.2.3"),
                Path::new(os),
                Path::new("arm64"),
                bin,
                out,
            ],
        )
    }

    fn listing(archive: &Path) -> Vec<String> {
        let output = Command::new("tar")
            .arg("-tzf")
            .arg(archive)
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", stderr(&output));
        let mut names: Vec<String> = stdout(&output).lines().map(str::to_owned).collect();
        names.sort();
        names
    }

    #[test]
    fn package_makes_one_folder_per_archive() {
        let (_dir, bin, out) = package_dirs("");
        let output = package("linux", &bin, &out);
        assert!(output.status.success(), "{}", stderr(&output));

        let mut archives: Vec<String> = fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        archives.sort();
        assert_eq!(
            archives,
            [
                "equil-publisher-1.2.3-linux-arm64.tar.gz",
                "equilauncher-demo-1.2.3-linux-arm64.tar.gz",
            ]
        );
        assert_eq!(
            listing(&out.join("equil-publisher-1.2.3-linux-arm64.tar.gz")),
            [
                "equil-publisher-1.2.3-linux-arm64/",
                "equil-publisher-1.2.3-linux-arm64/LICENSE",
                "equil-publisher-1.2.3-linux-arm64/equil-publisher",
            ]
        );
        assert_eq!(
            listing(&out.join("equilauncher-demo-1.2.3-linux-arm64.tar.gz")),
            [
                "equilauncher-demo-1.2.3-linux-arm64/",
                "equilauncher-demo-1.2.3-linux-arm64/LICENSE",
                "equilauncher-demo-1.2.3-linux-arm64/equilauncher",
            ]
        );
    }

    #[test]
    fn package_replaces_an_existing_archive() {
        let (_dir, bin, out) = package_dirs("");
        assert!(package("linux", &bin, &out).status.success());
        fs::write(bin.join("equil-publisher"), "equil-publisher v2").unwrap();
        let output = package("linux", &bin, &out);
        assert!(output.status.success(), "{}", stderr(&output));

        let archive = out.join("equil-publisher-1.2.3-linux-arm64.tar.gz");
        let content = Command::new("tar")
            .arg("-xzOf")
            .arg(&archive)
            .arg("equil-publisher-1.2.3-linux-arm64/equil-publisher")
            .output()
            .unwrap();
        assert_eq!(stdout(&content), "equil-publisher v2");
        assert_eq!(listing(&archive).len(), 3);
    }

    #[test]
    fn package_fails_for_a_missing_binary() {
        let (_dir, bin, out) = package_dirs("");
        fs::remove_file(bin.join("equilauncher")).unwrap();
        let output = package("linux", &bin, &out);
        assert!(!output.status.success());
        assert!(stderr(&output).contains("equilauncher"));
    }

    #[test]
    fn package_expects_exe_files_on_windows() {
        let (_dir, bin, out) = package_dirs("");
        let output = package("windows", &bin, &out);
        assert!(!output.status.success());
        assert!(stderr(&output).contains("equil-publisher.exe"));
    }

    #[test]
    fn smoke_fails_for_another_version() {
        let dir = tempfile::tempdir().unwrap();
        let fake = write(&dir, "fake", "#!/bin/sh\necho 'equil-publisher 9.9.9'\n");
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let output = run("release-smoke.sh", &[&fake]);
        assert!(!output.status.success());
        assert!(stderr(&output).contains("9.9.9"), "{}", stderr(&output));
        assert!(!stdout(&output).contains("smoke: ok"));
    }
}
