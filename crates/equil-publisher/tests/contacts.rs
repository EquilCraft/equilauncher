// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use equil_format::contacts::Contacts;
use equil_publisher::publish::{PublishError, publish};
use support::Fixture;

const LINES: [&str; 2] = [
    "Discord: [our server](https://discord.gg/x)",
    "E-mail: admin@example.org",
];

fn toml_with_lines() -> String {
    format!("contacts = [\"{}\", \"{}\"]\n", LINES[0], LINES[1])
}

fn json_text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

#[tokio::test]
async fn contacts_reach_every_profile_manifest() {
    let fx = Fixture::new();
    fx.write("publisher.toml", toml_with_lines().as_bytes());
    fx.publish().await;
    for id in ["alpha", "beta"] {
        assert_eq!(
            fx.manifest(id).contacts,
            Contacts(LINES.iter().map(|l| (*l).to_owned()).collect()),
            "{id}"
        );
    }
}

#[tokio::test]
async fn no_config_file_means_no_contacts_key() {
    let fx = Fixture::new();
    fx.publish().await;
    for id in ["alpha", "beta"] {
        assert!(
            !json_text(fx.manifest_bytes(id)).contains("contacts"),
            "{id}"
        );
    }
}

#[tokio::test]
async fn empty_contacts_list_means_no_key() {
    let fx = Fixture::new();
    fx.write("publisher.toml", b"contacts = []\n");
    fx.publish().await;
    for id in ["alpha", "beta"] {
        assert!(
            !json_text(fx.manifest_bytes(id)).contains("contacts"),
            "{id}"
        );
    }
}

#[tokio::test]
async fn editing_contacts_bumps_every_sequence_and_a_rerun_changes_nothing() {
    let fx = Fixture::new();
    fx.publish().await;
    let first = fx.publish().await;
    assert!(first.profiles.iter().all(|p| !p.changed && p.sequence == 1));

    fx.write("publisher.toml", toml_with_lines().as_bytes());
    let bumped = fx.publish().await;
    assert!(
        bumped.profiles.iter().all(|p| p.changed && p.sequence == 2),
        "{:?}",
        bumped.profiles
    );

    let rerun = fx.publish().await;
    assert!(
        rerun.profiles.iter().all(|p| !p.changed && p.sequence == 2),
        "{:?}",
        rerun.profiles
    );
}

#[tokio::test]
async fn unknown_key_is_a_config_error() {
    let fx = Fixture::new();
    fx.write("publisher.toml", b"contact = [\"typo\"]\n");
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(
        matches!(&err, PublishError::Config { path, .. } if path.ends_with("publisher.toml")),
        "{err}"
    );
}

#[tokio::test]
async fn invalid_toml_is_a_config_error() {
    let fx = Fixture::new();
    fx.write("publisher.toml", b"contacts = [\n");
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::Config { .. }), "{err}");
}
