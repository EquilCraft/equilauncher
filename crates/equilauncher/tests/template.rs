//! The launcher template's `launcher.toml` and branding must embed cleanly, so
//! a new project starts from a file that works.

use std::path::Path;

use equil_format::project::embed::embed;

#[test]
fn the_template_embeds_with_only_the_no_public_keys_warning() {
    let toml = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/launcher/launcher.toml");
    let out = tempfile::tempdir().unwrap();

    let report = embed(&toml, out.path(), Some("1")).unwrap();

    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(
        report.warnings[0].contains("`public_keys` is empty"),
        "{:?}",
        report.warnings
    );
}
