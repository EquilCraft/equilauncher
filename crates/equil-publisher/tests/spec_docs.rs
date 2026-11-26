//! Checks the documents of `docs/en/` and `docs/ru/` (the spec, the guides and
//! the indexes): the two languages mirror each other, tagged examples parse
//! with the real types, relative links resolve. Also checks the links of the
//! template READMEs, which point into the `equilauncher/` submodule of a
//! project repository.

// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use equil_api::wire::{
    Account, CreateSession, ErrorBody, ExtendedSession, GameSession, LoginRequest, LoginResponse,
    LogoutRequest, Meta, ProfileList, RefreshRequest, Tokens,
};
use equil_api::yggdrasil::{GameProfile, JoinRequest, Metadata, ProfileRef, YggdrasilError};
use equil_format::assets::AssetList;
use equil_format::manifest::Manifest;
use equil_format::profile::ProfileFile;
use equil_format::project::{ProjectToml, unknown_keys};
use equil_format::release::ReleaseManifest;
use equil_format::signed_ref::SignedRef;
use equil_publisher::publish::publish;
use serde::de::DeserializeOwned;
use support::Fixture;

// ---------------------------------------------------------------------------
// The line parser

#[derive(Debug, PartialEq, Eq)]
struct Heading {
    level: usize,
    text: String,
    line: usize,
}

/// A fenced code block. `info` is the trimmed rest of the opening fence line.
#[derive(Debug, PartialEq, Eq)]
struct CodeBlock {
    info: String,
    body: String,
    line: usize,
}

impl CodeBlock {
    fn language(&self) -> &str {
        self.info.split_whitespace().next().unwrap_or("")
    }

    fn tag(&self) -> Option<&str> {
        self.info.split_whitespace().nth(1)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Link {
    target: String,
    line: usize,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Doc {
    headings: Vec<Heading>,
    blocks: Vec<CodeBlock>,
    links: Vec<Link>,
    /// The line of a fence that is never closed.
    unclosed_fence: Option<usize>,
}

/// A line starting with a triple backtick opens or closes a fence. Headings
/// and links are looked for outside fences only. Lines are 1-based.
fn parse(text: &str) -> Doc {
    let mut doc = Doc::default();
    let mut open: Option<(String, usize, Vec<&str>)> = None;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if let Some(rest) = line.strip_prefix("```") {
            match open.take() {
                Some((info, line, body)) => doc.blocks.push(CodeBlock {
                    info,
                    body: body.join("\n"),
                    line,
                }),
                None => open = Some((rest.trim().to_owned(), number, Vec::new())),
            }
            continue;
        }
        if let Some((_, _, body)) = &mut open {
            body.push(line);
            continue;
        }
        if let Some(heading) = heading(line, number) {
            doc.headings.push(heading);
        }
        doc.links.extend(links(line, number));
    }
    doc.unclosed_fence = open.map(|(_, line, _)| line);
    doc
}

fn heading(line: &str, number: usize) -> Option<Heading> {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let text = line[level..].strip_prefix(' ')?;
    Some(Heading {
        level,
        text: text.trim().to_owned(),
        line: number,
    })
}

/// Every `](target)` on the line. A title after the target is dropped.
fn links(line: &str, number: usize) -> Vec<Link> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("](") {
        let after = &rest[start + 2..];
        let Some(end) = after.find(')') else { break };
        let target = after[..end].split_whitespace().next().unwrap_or("");
        out.push(Link {
            target: target.to_owned(),
            line: number,
        });
        rest = &after[end + 1..];
    }
    out
}

// ---------------------------------------------------------------------------
// The documents on disk

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn docs_dir() -> PathBuf {
    repo_root().join("docs")
}

/// Every `*.md` under `dir` as (path relative to `dir` with `/`, text),
/// sorted. A missing directory is an empty one.
fn read_docs(dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    collect(dir, "", &mut out);
    out.sort();
    out
}

fn collect(dir: &Path, prefix: &str, out: &mut Vec<(String, String)>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return,
        Err(e) => panic!("{}: {e}", dir.display()),
    };
    for entry in entries {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let rel = format!("{prefix}{name}");
        if path.is_dir() {
            collect(&path, &format!("{rel}/"), out);
        } else if name.ends_with(".md") {
            out.push((rel, fs::read_to_string(&path).unwrap()));
        }
    }
}

// ---------------------------------------------------------------------------
// en/ru parity

/// Problems of `ru` against `en`: missing or extra files, then per pair the
/// heading levels and the code blocks.
fn mirror_problems(en: &[(String, String)], ru: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (name, _) in en {
        if !ru.iter().any(|(other, _)| other == name) {
            out.push(format!("{name}: missing in ru"));
        }
    }
    for (name, _) in ru {
        if !en.iter().any(|(other, _)| other == name) {
            out.push(format!("{name}: missing in en"));
        }
    }
    for (name, en_text) in en {
        if let Some((_, ru_text)) = ru.iter().find(|(other, _)| other == name) {
            out.extend(pair_problems(name, en_text, ru_text));
        }
    }
    out
}

fn pair_problems(name: &str, en_text: &str, ru_text: &str) -> Vec<String> {
    let (en, ru) = (parse(en_text), parse(ru_text));
    let mut out = Vec::new();
    for (lang, doc) in [("en", &en), ("ru", &ru)] {
        if let Some(line) = doc.unclosed_fence {
            out.push(format!("{name}: {lang} line {line}: fence is never closed"));
        }
    }
    if en.headings.len() != ru.headings.len() {
        out.push(format!(
            "{name}: heading count differs: en has {}, ru has {}",
            en.headings.len(),
            ru.headings.len()
        ));
    }
    for (i, (a, b)) in en.headings.iter().zip(&ru.headings).enumerate() {
        if a.level != b.level {
            out.push(format!(
                "{name}: heading #{}: level differs: en line {} has {} (`{}`), ru line {} has {} (`{}`)",
                i + 1,
                a.line,
                a.level,
                a.text,
                b.line,
                b.level,
                b.text
            ));
        }
    }
    if en.blocks.len() != ru.blocks.len() {
        out.push(format!(
            "{name}: code block count differs: en has {}, ru has {}",
            en.blocks.len(),
            ru.blocks.len()
        ));
    }
    for (i, (a, b)) in en.blocks.iter().zip(&ru.blocks).enumerate() {
        if a.info != b.info || a.body != b.body {
            out.push(format!(
                "{name}: code block #{}: en line {} and ru line {} differ",
                i + 1,
                a.line,
                b.line
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Tagged examples

fn json_into<T: DeserializeOwned>(body: &str) -> Result<(), String> {
    serde_json::from_str::<T>(body)
        .map(drop)
        .map_err(|e| e.to_string())
}

/// A `launcher.toml` example: it parses and names no key this version does
/// not know.
fn launcher_example(body: &str) -> Result<(), String> {
    ProjectToml::parse(body).map_err(|e| e.to_string())?;
    let unknown = unknown_keys(body);
    if unknown.is_empty() {
        Ok(())
    } else {
        Err(format!("unknown keys: {}", unknown.join(", ")))
    }
}

/// Parses `body` with the type the tag names.
async fn check_example(language: &str, tag: &str, body: &str) -> Result<(), String> {
    let bytes = body.as_bytes();
    match (language, tag) {
        ("toml", "profile") => ProfileFile::from_toml(body)
            .map(drop)
            .map_err(|e| e.to_string()),
        ("toml", "launcher") => launcher_example(body),
        ("toml", "publisher") => {
            let fx = Fixture::new();
            fx.write("publisher.toml", bytes);
            publish(fx.store(), &fx.options())
                .await
                .map(drop)
                .map_err(|e| e.to_string())
        }
        ("json", "manifest") => Manifest::from_json(bytes)
            .map(drop)
            .map_err(|e| e.to_string()),
        ("json", "signed-ref") => SignedRef::from_json(bytes)
            .map(drop)
            .map_err(|e| e.to_string()),
        ("json", "asset-list") => AssetList::from_json(bytes)
            .map(drop)
            .map_err(|e| e.to_string()),
        ("json", "release") => ReleaseManifest::from_json(bytes)
            .map(drop)
            .map_err(|e| e.to_string()),
        ("json", "meta") => json_into::<Meta>(body),
        ("json", "login-request") => json_into::<LoginRequest>(body),
        ("json", "login-response") => json_into::<LoginResponse>(body),
        ("json", "tokens") => json_into::<Tokens>(body),
        ("json", "refresh-request") => json_into::<RefreshRequest>(body),
        ("json", "logout-request") => json_into::<LogoutRequest>(body),
        ("json", "account") => json_into::<Account>(body),
        ("json", "profile-list") => json_into::<ProfileList>(body),
        ("json", "create-session") => json_into::<CreateSession>(body),
        ("json", "session") => json_into::<GameSession>(body),
        ("json", "extended-session") => json_into::<ExtendedSession>(body),
        ("json", "error") => json_into::<ErrorBody>(body),
        ("json", "ygg-metadata") => json_into::<Metadata>(body),
        ("json", "ygg-join") => json_into::<JoinRequest>(body),
        ("json", "ygg-profile") => json_into::<GameProfile>(body),
        ("json", "ygg-profile-refs") => json_into::<Vec<ProfileRef>>(body),
        ("json", "ygg-error") => json_into::<YggdrasilError>(body),
        _ => Err(format!("unknown tag `{language} {tag}`")),
    }
}

/// Problems of every tagged example of one document.
async fn example_problems(name: &str, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for block in parse(text).blocks {
        let Some(tag) = block.tag() else { continue };
        if let Err(reason) = check_example(block.language(), tag, &block.body).await {
            out.push(format!("{name}: line {}: {reason}", block.line));
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Relative links

/// The GitHub slug of a heading: lowercased, spaces to `-`, anything but
/// alphanumerics, `-` and `_` dropped.
fn slug(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// The anchors of a document in heading order. The n-th repeat of a slug
/// gets the suffix `-n`.
fn anchors(doc: &Doc) -> Vec<String> {
    let mut seen: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for heading in &doc.headings {
        let base = slug(&heading.text);
        let repeats = seen.entry(base.clone()).or_insert(0);
        out.push(if *repeats == 0 {
            base
        } else {
            format!("{base}-{repeats}")
        });
        *repeats += 1;
    }
    out
}

/// Problems of the relative links of one document that lives at `file`.
///
/// A link is resolved from the directory of `file`. With `submodule_root` set,
/// a link that starts with `equilauncher/` is resolved from that directory
/// instead: in a project repository the submodule `equilauncher/` holds this
/// repository, so its place here is the root.
fn link_problems(file: &Path, submodule_root: Option<&Path>, text: &str) -> Vec<String> {
    let doc = parse(text);
    let mut out = Vec::new();
    for link in &doc.links {
        let target = link.target.as_str();
        let external = ["http://", "https://", "mailto:"]
            .iter()
            .any(|scheme| target.starts_with(scheme));
        let (path, fragment) = target.split_once('#').unwrap_or((target, ""));
        if external {
            continue;
        }
        let anchor_problem = || {
            format!(
                "{}: line {}: broken anchor `{target}`",
                file.display(),
                link.line
            )
        };
        if path.is_empty() {
            if !fragment.is_empty() && !anchors(&doc).iter().any(|a| a == fragment) {
                out.push(anchor_problem());
            }
            continue;
        }
        let (base, path) = match (submodule_root, path.strip_prefix("equilauncher/")) {
            (Some(root), Some(inside)) => (root, inside),
            _ => (file.parent().unwrap_or(Path::new("")), path),
        };
        let mut resolved = base.to_path_buf();
        for component in path.split('/') {
            match component {
                "" | "." => {}
                ".." => {
                    resolved.pop();
                }
                other => resolved.push(other),
            }
        }
        if !resolved.exists() {
            out.push(format!(
                "{}: line {}: broken link `{target}`",
                file.display(),
                link.line
            ));
        } else if !fragment.is_empty()
            && path.ends_with(".md")
            && let Ok(content) = fs::read_to_string(&resolved)
            && !anchors(&parse(&content)).iter().any(|a| a == fragment)
        {
            out.push(anchor_problem());
        }
    }
    out
}

fn report(problems: &[String]) {
    assert!(
        problems.is_empty(),
        "{} problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

// ---------------------------------------------------------------------------
// The harness over the real docs

#[test]
fn ru_mirrors_en() {
    let root = docs_dir();
    let en = read_docs(&root.join("en"));
    let ru = read_docs(&root.join("ru"));
    report(&mirror_problems(&en, &ru));
}

#[test]
fn template_readme_links_resolve() {
    let root = repo_root();
    let mut problems = Vec::new();
    for template in ["client", "launcher"] {
        for name in ["README.md", "README.ru.md"] {
            let file = root.join("templates").join(template).join(name);
            let text = fs::read_to_string(&file).unwrap();
            problems.extend(link_problems(&file, Some(&root), &text));
        }
    }
    report(&problems);
}

#[tokio::test]
async fn examples_parse() {
    let mut problems = Vec::new();
    for (name, text) in read_docs(&docs_dir().join("en")) {
        problems.extend(example_problems(&name, &text).await);
    }
    report(&problems);
}

#[test]
fn relative_links_resolve() {
    let mut problems = Vec::new();
    for lang in ["en", "ru"] {
        let dir = docs_dir().join(lang);
        for (name, text) in read_docs(&dir) {
            problems.extend(link_problems(&dir.join(name), None, &text));
        }
    }
    report(&problems);
}

// ---------------------------------------------------------------------------
// Unit tests of the parser and the checks

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str, text: &str) -> Vec<(String, String)> {
        vec![(name.to_owned(), text.to_owned())]
    }

    #[test]
    fn headings_need_one_to_six_hashes_and_a_space() {
        let doc = parse("# One\n###### Six\n####### Seven\n#NoSpace\ntext # not\n##  Padded  \n");
        let got: Vec<_> = doc
            .headings
            .iter()
            .map(|h| (h.level, h.text.as_str()))
            .collect();
        assert_eq!(got, [(1, "One"), (6, "Six"), (2, "Padded")]);
    }

    #[test]
    fn a_heading_inside_a_fence_is_ignored() {
        let doc = parse("# Real\n```toml\n# comment\n## also not\n```\n## After\n");
        let got: Vec<_> = doc.headings.iter().map(|h| (h.level, h.line)).collect();
        assert_eq!(got, [(1, 1), (2, 6)]);
        assert_eq!(doc.blocks.len(), 1);
        assert_eq!(doc.blocks[0].body, "# comment\n## also not");
        assert_eq!(doc.unclosed_fence, None);
    }

    #[test]
    fn crlf_input_parses_like_lf() {
        let lf = "# T\n```json meta\n{\"a\": 1}\n```\n[x](a.md)\n";
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(parse(&crlf), parse(lf));
        assert_eq!(parse(&crlf).blocks[0].body, "{\"a\": 1}");
    }

    #[test]
    fn info_string_gives_language_and_tag() {
        let doc = parse(
            "```toml publisher\na\n```\n```json\nb\n```\n```\nc\n```\n```  json   manifest  \nd\n```\n",
        );
        let got: Vec<_> = doc.blocks.iter().map(|b| (b.language(), b.tag())).collect();
        assert_eq!(
            got,
            [
                ("toml", Some("publisher")),
                ("json", None),
                ("", None),
                ("json", Some("manifest"))
            ]
        );
        assert_eq!(doc.blocks[3].info, "json   manifest");
    }

    #[test]
    fn unclosed_fence_is_reported() {
        let doc = parse("text\n```json\n{}\n");
        assert_eq!(doc.unclosed_fence, Some(2));
        assert!(doc.blocks.is_empty());
        let problems = pair_problems("a.md", "```json\n", "x\n");
        assert!(
            problems.iter().any(|p| p.contains("never closed")),
            "{problems:?}"
        );
    }

    #[test]
    fn links_are_found_outside_fences_only() {
        let doc = parse(
            "see [a](a.md#top), [b](https://x.org) and [c](../b.md \"title\")\n```\n[d](d.md)\n```\n[e](#here)\n",
        );
        let got: Vec<_> = doc
            .links
            .iter()
            .map(|l| (l.target.as_str(), l.line))
            .collect();
        assert_eq!(
            got,
            [
                ("a.md#top", 1),
                ("https://x.org", 1),
                ("../b.md", 1),
                ("#here", 5)
            ]
        );
    }

    #[test]
    fn a_missing_directory_counts_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(read_docs(&dir.path().join("nope")).is_empty());
    }

    #[test]
    fn read_docs_walks_recursively_over_markdown_only() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("spec")).unwrap();
        fs::write(dir.path().join("spec/b.md"), "b").unwrap();
        fs::write(dir.path().join("a.md"), "a").unwrap();
        fs::write(dir.path().join("note.txt"), "x").unwrap();
        let names: Vec<_> = read_docs(dir.path()).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["a.md", "spec/b.md"]);
    }

    #[test]
    fn matching_pair_has_no_problems() {
        let en = "# A\n## B\n```toml\nx = 1\n```\n";
        let ru = "# Я\n## Б\n```toml\nx = 1\n```\n";
        assert!(mirror_problems(&named("f.md", en), &named("f.md", ru)).is_empty());
    }

    #[test]
    fn mismatched_code_block_is_reported() {
        let en = "# A\n```toml\nx = 1\n```\n```json\n{}\n```\n";
        let ru = "# A\n```toml\nx = 2\n```\n```json meta\n{}\n```\n";
        let problems = mirror_problems(&named("f.md", en), &named("f.md", ru));
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems[0].contains("code block #1"), "{problems:?}");
        assert!(problems[1].contains("code block #2"), "{problems:?}");
    }

    #[test]
    fn code_block_count_difference_is_reported() {
        let problems = pair_problems("f.md", "# A\n```\nx\n```\n", "# A\n");
        assert!(
            problems
                .iter()
                .any(|p| p.contains("code block count differs")),
            "{problems:?}"
        );
    }

    #[test]
    fn mismatched_heading_level_is_reported() {
        let problems = pair_problems("f.md", "# A\n## B\n", "# A\n### B\n");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("heading #2"), "{problems:?}");
        assert!(problems[0].contains("level differs"), "{problems:?}");
    }

    #[test]
    fn heading_count_difference_is_reported() {
        let problems = pair_problems("f.md", "# A\n## B\n", "# A\n");
        assert!(
            problems.iter().any(|p| p.contains("heading count differs")),
            "{problems:?}"
        );
    }

    #[test]
    fn missing_and_extra_files_are_reported() {
        let en = vec![("a.md".to_owned(), "# A".to_owned())];
        let ru = vec![("b.md".to_owned(), "# B".to_owned())];
        let problems = mirror_problems(&en, &ru);
        assert_eq!(problems, ["a.md: missing in ru", "b.md: missing in en"]);
    }

    #[tokio::test]
    async fn an_unknown_tag_is_reported() {
        let problems = example_problems("f.md", "# A\n```json nonsense\n{}\n```\n").await;
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("unknown tag `json nonsense`"),
            "{problems:?}"
        );
        assert!(problems[0].contains("f.md: line 2"), "{problems:?}");
    }

    #[tokio::test]
    async fn untagged_blocks_are_not_checked() {
        assert!(
            example_problems("f.md", "```json\nnot json\n```\n")
                .await
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_bad_tagged_example_is_reported() {
        let text = "```toml profile\nmain_class = 1\n```\n```json tokens\n{}\n```\n";
        let problems = example_problems("f.md", text).await;
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[tokio::test]
    async fn a_good_tagged_example_passes() {
        let text = "```toml profile\nmain_class = \"a.B\"\nclasspath = [\"x.jar\"]\n\n[java]\ndir = \"rt\"\nexecutable = \"bin/java\"\n```\n";
        assert_eq!(example_problems("f.md", text).await, Vec::<String>::new());
    }

    const LAUNCHER_FULL: &str = r##"backend_url = "https://play.example.org/"
project_name = "my-project"
public_keys = ["AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="]
max_accounts = 3
parallel_downloads = 10
ram_cap_gb = 16
ram_share_percent = 60
hide_to_tray = true
language = "ru"
default_language = "en"

[branding]
name = "My Project"
gold = "#2fb7a5"
logo = "branding/logo.svg"
backlight = "branding/backlight.png"
tray_icon = "branding/tray.png"

[fonts]
ui = ["fonts/Main-Regular.ttf", "fonts/Main-Bold.ttf"]
mono = "fonts/Mono-Regular.ttf"
"##;

    #[tokio::test]
    async fn a_full_launcher_example_passes() {
        let text = format!("```toml launcher\n{LAUNCHER_FULL}```\n");
        assert_eq!(example_problems("f.md", &text).await, Vec::<String>::new());
    }

    #[tokio::test]
    async fn an_unknown_launcher_key_is_reported() {
        let body = format!("colour = 1\n{LAUNCHER_FULL}\n[fonts.extra]\nx = 1\n");
        let text = format!("```toml launcher\n{body}```\n");
        let problems = example_problems("f.md", &text).await;
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("unknown keys: colour, fonts.extra"),
            "{problems:?}"
        );
    }

    #[tokio::test]
    async fn a_bad_launcher_value_is_reported() {
        let body = LAUNCHER_FULL.replace("ram_share_percent = 60", "ram_share_percent = 0");
        let text = format!("```toml launcher\n{body}```\n");
        let problems = example_problems("f.md", &text).await;
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("ram_share_percent"), "{problems:?}");
    }

    #[test]
    fn slugs_follow_github() {
        for (heading, want) in [
            ("Hashes, keys and signatures", "hashes-keys-and-signatures"),
            ("`publisher.toml`", "publishertoml"),
            ("GET /meta", "get-meta"),
            ("POST /sessions/{id}/extend", "post-sessionsidextend"),
            ("max_accounts", "max_accounts"),
            (
                "Порядковый номер и защита от отката",
                "порядковый-номер-и-защита-от-отката",
            ),
        ] {
            assert_eq!(slug(heading), want, "{heading}");
        }
    }

    #[test]
    fn repeated_headings_get_numbered_anchors() {
        assert_eq!(anchors(&parse("# A\n## A\n### A\n")), ["a", "a-1", "a-2"]);
    }

    #[test]
    fn a_broken_relative_link_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("spec")).unwrap();
        fs::write(
            dir.path().join("spec/real.md"),
            "# Real heading\n## Real heading\n",
        )
        .unwrap();
        fs::write(dir.path().join("top.yaml"), "").unwrap();
        let file = dir.path().join("spec/a.md");
        let text = "# Here\n[ok](real.md#real-heading-1) [self](#here) [yaml](../top.yaml#/paths) \
                    [dot](./real.md) [web](https://x.org/y#z) [mail](mailto:a@b.c) \
                    [x](real.md#x) [nope](#nope) [bad](missing.md) [bad2](../nope/x.md#a)\n";
        let problems = link_problems(&file, None, text);
        assert_eq!(problems.len(), 4, "{problems:?}");
        assert!(
            problems[0].contains("broken anchor `real.md#x`"),
            "{problems:?}"
        );
        assert!(
            problems[1].contains("broken anchor `#nope`"),
            "{problems:?}"
        );
        assert!(
            problems[2].contains("broken link `missing.md`"),
            "{problems:?}"
        );
        assert!(
            problems[3].contains("broken link `../nope/x.md#a`"),
            "{problems:?}"
        );
    }

    #[test]
    fn a_submodule_link_resolves_from_the_submodule_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("docs/en")).unwrap();
        fs::create_dir_all(root.join("templates/x")).unwrap();
        fs::write(root.join("docs/en/g.md"), "# Guide\n").unwrap();
        fs::write(root.join("templates/x/RELEASE.md"), "# Release\n").unwrap();
        let file = root.join("templates/x/README.md");
        let text = "[ok](equilauncher/docs/en/g.md#guide) [near](RELEASE.md#release) \
                    [anchor](equilauncher/docs/en/g.md#nope) [gone](equilauncher/docs/en/h.md) \
                    [far](docs/en/g.md)\n";
        let problems = link_problems(&file, Some(root), text);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(
            problems[0].contains("broken anchor `equilauncher/docs/en/g.md#nope`"),
            "{problems:?}"
        );
        assert!(
            problems[1].contains("broken link `equilauncher/docs/en/h.md`"),
            "{problems:?}"
        );
        assert!(
            problems[2].contains("broken link `docs/en/g.md`"),
            "{problems:?}"
        );
        // Without the root the submodule path is looked up next to the README.
        let without = link_problems(&file, None, "[a](equilauncher/docs/en/g.md)\n");
        assert_eq!(without.len(), 1, "{without:?}");
    }
}
