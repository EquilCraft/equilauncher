// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use equil_format::contacts::Contacts;
use equil_format::profile::ProfileFile;

const ATTACH_FLAG: &str = "-XX:+DisableAttachMechanism";

fn template_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/client")
}

fn read(relative: &str) -> String {
    std::fs::read_to_string(template_dir().join(relative)).unwrap()
}

fn profile(relative: &str) -> ProfileFile {
    ProfileFile::from_toml(&read(relative)).unwrap()
}

#[test]
fn profiles_parse_with_the_expected_versions() {
    for (file, version, main_class, java_dir) in [
        (
            "classic/profile.toml",
            "1.7.10",
            "net.minecraft.launchwrapper.Launch",
            "runtimes/java8",
        ),
        (
            "latest/profile.toml",
            "26.3",
            "net.minecraft.client.main.Main",
            "runtimes/java25",
        ),
    ] {
        let p = profile(file);
        assert_eq!(p.minecraft_version.as_deref(), Some(version), "{file}");
        assert_eq!(p.main_class, main_class, "{file}");
        assert_eq!(p.jvm_args.first().map(String::as_str), Some(ATTACH_FLAG));
        assert_eq!(
            p.jvm_args[1..],
            [
                "-Xmx${max_memory}M",
                "-Djava.library.path=${natives_dir}",
                "-cp",
                "${classpath}"
            ],
            "{file}"
        );
        assert_eq!(p.java.unwrap().dir.as_str(), java_dir, "{file}");
        assert!(!p.strict.is_empty(), "{file}");
        assert!(!p.test, "{file}");
    }
}

#[test]
fn classic_has_forge_and_per_platform_natives() {
    let p = profile("classic/profile.toml");
    assert!(
        p.game_args
            .windows(2)
            .any(|w| w == ["--tweakClass", "cpw.mods.fml.common.launcher.FMLTweaker"])
    );
    // 1.7.10 does not start without it.
    assert!(
        p.game_args
            .windows(2)
            .any(|w| w == ["--userProperties", "{}"])
    );
    let oses: Vec<_> = p.platforms.iter().map(|s| s.os).collect();
    assert_eq!(oses.len(), 3);
    assert!(p.platforms.iter().all(|s| s.natives_dir.is_some()));
}

#[test]
fn classic_does_not_start_on_the_first_thread() {
    // LWJGL2 hangs on macOS with it.
    let p = profile("classic/profile.toml");
    assert!(
        p.platforms
            .iter()
            .flat_map(|s| &s.jvm_args)
            .chain(&p.jvm_args)
            .all(|a| a != "-XstartOnFirstThread")
    );
}

#[test]
fn publisher_toml_has_valid_contacts() {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Publisher {
        contacts: Contacts,
    }
    let p: Publisher = toml::from_str(&read("publisher.toml")).unwrap();
    assert!(!p.contacts.is_empty());
}

fn workflow(relative: &str) -> serde_json::Value {
    let output = Command::new("ruby")
        .args([
            "-ryaml",
            "-rjson",
            "-e",
            "puts JSON.generate(YAML.load_file(ARGV[0]))",
        ])
        .arg(template_dir().join(relative))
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
fn workflows_parse_and_publish_on_push_and_dispatch() {
    for (file, checkout) in [
        (".github/workflows/publish.yml", "actions/checkout@v5"),
        (".gitea/workflows/publish.yml", "actions/checkout@v4"),
    ] {
        let wf = workflow(file);
        // YAML 1.1 reads the key `on` as the boolean `true`.
        let on = wf.get("on").or_else(|| wf.get("true")).unwrap();
        assert!(on.get("push").is_some(), "{file}");
        assert!(on.get("workflow_dispatch").is_some(), "{file}");

        let steps = wf["jobs"]["publish"]["steps"].as_array().unwrap();
        assert_eq!(steps[0]["uses"], checkout, "{file}");
        assert_eq!(steps[0]["with"]["submodules"], "recursive", "{file}");
        assert_eq!(steps[0]["with"]["lfs"], true, "{file}");

        let runs: String = steps
            .iter()
            .filter_map(|s| s["run"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            runs.contains("cargo install --path equilauncher/crates/equil-publisher"),
            "{file}"
        );
        assert!(
            runs.contains("equil-publisher publish --repo . --storage \"$EQUIL_STORAGE\""),
            "{file}"
        );
        assert!(runs.contains("--webhook"), "{file}");
    }
}

/// The heading levels, and the commands of the code blocks. A line of the
/// layout block is compared by its path only: the notes are translated.
fn headings_and_code(text: &str) -> (Vec<usize>, Vec<String>) {
    let mut levels = Vec::new();
    let mut code = Vec::new();
    let mut block: Option<String> = None;
    for line in text.lines() {
        if line.starts_with("```") {
            match block.take() {
                Some(done) => code.push(done),
                None => block = Some(String::new()),
            }
        } else if let Some(b) = block.as_mut() {
            b.push_str(line.split("  ").next().unwrap_or(line));
            b.push('\n');
        } else if line.starts_with('#') {
            levels.push(line.chars().take_while(|c| *c == '#').count());
        }
    }
    (levels, code)
}

#[test]
fn readmes_have_the_same_structure() {
    let en = headings_and_code(&read("README.md"));
    let ru = headings_and_code(&read("README.ru.md"));
    assert_eq!(en, ru);
}

/// The heading levels, the shape of every table (rows and columns) and the
/// code blocks of a page.
fn page_structure(text: &str) -> (Vec<usize>, Vec<(usize, usize)>, Vec<String>) {
    let mut levels = Vec::new();
    let mut tables: Vec<(usize, usize)> = Vec::new();
    let mut code = Vec::new();
    let mut block: Option<String> = None;
    let mut in_table = false;
    for line in text.lines() {
        if line.starts_with("```") {
            match block.take() {
                Some(done) => code.push(done),
                None => block = Some(String::new()),
            }
        } else if let Some(b) = block.as_mut() {
            b.push_str(line);
            b.push('\n');
        } else if line.starts_with('#') {
            levels.push(line.chars().take_while(|c| *c == '#').count());
        } else if line.starts_with('|') {
            let columns = line.matches(" | ").count() + 1;
            match tables.last_mut() {
                Some((rows, _)) if in_table => *rows += 1,
                _ => tables.push((1, columns)),
            }
            in_table = true;
        } else {
            in_table = false;
        }
    }
    (levels, tables, code)
}

#[test]
fn the_compatibility_docs_have_the_same_structure() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs");
    let en = std::fs::read_to_string(docs.join("en/compatibility.md")).unwrap();
    let ru = std::fs::read_to_string(docs.join("ru/compatibility.md")).unwrap();
    let (en_structure, ru_structure) = (page_structure(&en), page_structure(&ru));
    assert!(!en_structure.1.is_empty());
    assert_eq!(en_structure, ru_structure);
}
