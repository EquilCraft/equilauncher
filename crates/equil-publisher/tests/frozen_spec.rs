//! Release 1.0 freezes spec version 1 and format version 1. This test keeps
//! the code constants, `docs/openapi.yaml` and every version quoted in the
//! documentation in step.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

use equil_api::SPEC_VERSION;
use equil_format::FORMAT_VERSION;

const FROZEN_HINT: &str = "spec version 1 and format version 1 are frozen for every 1.x release; \
see docs/en/spec/conventions.md#versions before changing them";

/// The patterns whose digits must equal the spec version.
const PATTERNS: [&str; 3] = [
    "Equil-Spec-Version:",
    "\"spec_version\":",
    // The YAML form, as in the examples of openapi.yaml.
    "spec_version:",
];

// ---------------------------------------------------------------------------
// The scanner

#[derive(Debug, PartialEq, Eq)]
struct Mismatch {
    file: String,
    line: usize,
    pattern: &'static str,
    found: String,
}

/// Finds the digits after each `pattern` (spaces allowed between). An
/// occurrence whose following text does not start with a digit is skipped.
fn digits_after(text: &str, pattern: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(pattern) {
        let start = from + at;
        let end = start + pattern.len();
        from = end;
        // `spec_version:` must not be the tail of a longer name.
        let before = text[..start].chars().next_back();
        if pattern == "spec_version:"
            && before.is_some_and(|c| c == '"' || c == '_' || c.is_alphanumeric())
        {
            continue;
        }
        let rest = text[end..].trim_start_matches([' ', '\t']);
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            found.push(digits);
        }
    }
    found
}

/// Scans one file. Returns every occurrence per pattern and the mismatches.
fn scan(file: &str, text: &str, expected: u32) -> (Vec<usize>, Vec<Mismatch>) {
    let mut counts = vec![0; PATTERNS.len()];
    let mut mismatches = Vec::new();
    for (index, line) in text.lines().enumerate() {
        for (slot, pattern) in PATTERNS.iter().enumerate() {
            for digits in digits_after(line, pattern) {
                counts[slot] += 1;
                if digits.parse::<u32>().ok() != Some(expected) {
                    mismatches.push(Mismatch {
                        file: file.to_string(),
                        line: index + 1,
                        pattern,
                        found: digits,
                    });
                }
            }
        }
    }
    (counts, mismatches)
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every scanned file: `*.md` under `docs/` and `templates/` (not in a
/// directory named `target`), `docs/openapi.yaml` and `README.md`.
fn scanned_files(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name == "target") {
                    continue;
                }
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    walk(&root.join("docs"), &mut files);
    walk(&root.join("templates"), &mut files);
    files.push(root.join("docs/openapi.yaml"));
    files.push(root.join("README.md"));
    files.sort();
    files
}

/// The value of the `version:` line of the top-level `info:` block.
fn openapi_info_version(yaml: &str) -> Option<String> {
    let mut in_info = false;
    for line in yaml.lines() {
        if line == "info:" {
            in_info = true;
        } else if in_info {
            if !line.is_empty() && !line.starts_with(' ') {
                return None;
            }
            if let Some(value) = line.strip_prefix("  version:") {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------
// The checks

#[test]
fn versions_are_frozen_at_one() {
    assert_eq!(SPEC_VERSION, 1, "{FROZEN_HINT}");
    assert_eq!(FORMAT_VERSION, 1, "{FROZEN_HINT}");
}

#[test]
fn openapi_info_version_is_the_spec_version() {
    let yaml = fs::read_to_string(repo_root().join("docs/openapi.yaml")).unwrap();
    let version = openapi_info_version(&yaml).expect("docs/openapi.yaml has no info.version");
    assert_eq!(version, "\"1\"", "{FROZEN_HINT}");
    assert_eq!(
        version.trim_matches('"'),
        SPEC_VERSION.to_string(),
        "info.version of docs/openapi.yaml differs from SPEC_VERSION; {FROZEN_HINT}"
    );
}

#[test]
fn quoted_spec_versions_equal_the_constant() {
    let root = repo_root();
    let mut totals = vec![0; PATTERNS.len()];
    let mut mismatches = Vec::new();
    for path in scanned_files(&root) {
        let text = fs::read_to_string(&path).unwrap();
        let name = path
            .strip_prefix(&root)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();
        let (counts, found) = scan(&name, &text, SPEC_VERSION);
        for (total, count) in totals.iter_mut().zip(counts) {
            *total += count;
        }
        mismatches.extend(found);
    }
    assert!(
        mismatches.is_empty(),
        "spec version quoted in the docs differs from SPEC_VERSION = {SPEC_VERSION}: \
         {mismatches:#?}\n{FROZEN_HINT}"
    );
    assert!(
        totals[0] > 0,
        "no `{}` found: the scanner is blind",
        PATTERNS[0]
    );
    assert!(
        totals[1] > 0,
        "no `{}` found: the scanner is blind",
        PATTERNS[1]
    );
}

// ---------------------------------------------------------------------------
// The scanner itself

#[test]
fn scanner_reports_a_mismatch_with_file_and_line() {
    let text = "ok\nSend `Equil-Spec-Version: 2` now\n{ \"spec_version\": 3 }\nspec_version: 1\n";
    let (counts, mismatches) = scan("docs/x.md", text, 1);
    assert_eq!(counts, vec![1, 1, 1]);
    assert_eq!(
        mismatches,
        vec![
            Mismatch {
                file: "docs/x.md".into(),
                line: 2,
                pattern: PATTERNS[0],
                found: "2".into(),
            },
            Mismatch {
                file: "docs/x.md".into(),
                line: 3,
                pattern: PATTERNS[1],
                found: "3".into(),
            },
        ]
    );
}

#[test]
fn scanner_ignores_text_without_digits() {
    let text = "Equil-Spec-Version: <n>\n\"spec_version\": \"x\"\nspec_version: none\nEquil-Spec-Version:\n";
    let (counts, mismatches) = scan("a.md", text, 1);
    assert_eq!(counts, vec![0, 0, 0]);
    assert!(mismatches.is_empty());
}

#[test]
fn scanner_does_not_count_the_json_form_as_the_yaml_form() {
    let (counts, mismatches) = scan("a.md", "\"spec_version\": 1\nmeta_spec_version: 9\n", 1);
    assert_eq!(counts, vec![0, 1, 0]);
    assert!(mismatches.is_empty());
}

#[test]
fn info_version_is_read_from_the_info_block_only() {
    let yaml = "openapi: 3.1.0\ninfo:\n  title: t\n  version: \"1\"\npaths:\n  version: \"9\"\n";
    assert_eq!(openapi_info_version(yaml).as_deref(), Some("\"1\""));
    assert_eq!(
        openapi_info_version("info:\n  title: t\nversion: \"1\"\n"),
        None
    );
}
