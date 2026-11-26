// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::fs;

use equil_format::hash::{Blake3Hash, hash_bytes};
use equil_format::manifest::{Category, FileEntry, FileRoot, Manifest, ObjectRef};
use equil_format::platform::{Arch, Os, PlatformFilter};
use equil_format::sign::{SecretKey, SignError};
use equil_format::signed_ref::{SignedRef, VerifyError, verify_object};
use equil_publisher::keygen::{KeyError, generate_key_file, load_signing_key};
use equil_publisher::publish::{PublishError, publish};
use equil_publisher::storage::{StorageError, open_store};
use support::{Fixture, SHARED_LIB, key, profile_id};

fn entry<'a>(manifest: &'a Manifest, root: FileRoot, path: &str) -> &'a FileEntry {
    manifest
        .files
        .iter()
        .find(|f| f.root == root && f.path.as_str() == path)
        .unwrap_or_else(|| panic!("no {root:?} entry `{path}`"))
}

fn windows() -> PlatformFilter {
    PlatformFilter {
        os: Os::Windows,
        arch: None,
    }
}

fn exact(os: Os, arch: Arch) -> PlatformFilter {
    PlatformFilter {
        os,
        arch: Some(arch),
    }
}

/// The hash a stored object is named by, from its key.
fn key_hash(key: &str) -> Blake3Hash {
    key.rsplit('/').next().unwrap().parse().unwrap()
}

#[tokio::test]
async fn publishes_the_fixture() {
    let fx = Fixture::new();
    let report = fx.publish().await;

    assert_eq!(report.skipped, 0);
    let sequences: Vec<_> = report
        .profiles
        .iter()
        .map(|p| (p.id.as_str(), p.sequence, p.changed))
        .collect();
    assert_eq!(sequences, [("alpha", 1, true), ("beta", 1, true)]);

    // Every stored object is named by its own hash and size.
    let objects = fx.objects();
    for (key, bytes) in &objects {
        let target = ObjectRef {
            hash: key_hash(key),
            size: bytes.len() as u64,
        };
        verify_object(bytes, &target).unwrap_or_else(|e| panic!("{key}: {e}"));
    }

    // 10 distinct file contents (the shared library is stored once) plus 2
    // manifests.
    assert_eq!(objects.len(), 10 + 2);
    assert_eq!(report.uploaded, objects.len() + 2);
    let shared = hash_bytes(SHARED_LIB);
    assert_eq!(
        objects
            .iter()
            .filter(|(k, _)| key_hash(k) == shared)
            .count(),
        1
    );

    // Refs open with the key and point at the manifests.
    let public = key().public_key();
    for id in ["alpha", "beta"] {
        fx.signed_ref(id)
            .open(&fx.manifest_bytes(id), &[public])
            .unwrap();
        assert!(matches!(
            fx.signed_ref(id).open(
                &fx.manifest_bytes(id),
                &[SecretKey::generate().unwrap().public_key()]
            ),
            Err(VerifyError::Signature(SignError::UntrustedKey))
        ));
        assert_eq!(fx.manifest(id).profile, profile_id(id));
    }
}

#[tokio::test]
async fn alpha_manifest_describes_every_file() {
    let fx = Fixture::new();
    fx.publish().await;
    let m = fx.manifest("alpha");
    assert_eq!(m.sequence, 1);
    assert_eq!(m.strict.len(), 1);
    assert_eq!(m.mod_groups.len(), 1);
    assert_eq!(m.mod_groups[0].id, "minimap");

    let paths: Vec<_> = m.files.iter().map(|f| (f.root, f.path.as_str())).collect();
    assert_eq!(
        paths,
        [
            (FileRoot::Client, "config/options.txt"),
            (FileRoot::Client, "libraries/lib.jar"),
            (FileRoot::Client, "mods/core.jar"),
            (FileRoot::Client, "mods/minimap.jar"),
            (FileRoot::Client, "natives/windows/lwjgl.dll"),
            (FileRoot::Java, "runtimes/java17-linux-x86_64/bin/java"),
            (FileRoot::Java, "runtimes/java17-linux-x86_64/lib/modules"),
            (FileRoot::Java, "runtimes/zulu17-windows-x86_64/bin/java"),
        ]
    );

    let client = |p| entry(&m, FileRoot::Client, p);
    assert_eq!(client("config/options.txt").category, Category::Once);
    assert_eq!(client("libraries/lib.jar").category, Category::Once);
    assert_eq!(client("mods/core.jar").category, Category::Strict);
    assert_eq!(client("mods/core.jar").group, None);
    assert_eq!(client("mods/minimap.jar").category, Category::Strict);
    assert_eq!(client("mods/minimap.jar").group.as_deref(), Some("minimap"));
    let natives = client("natives/windows/lwjgl.dll");
    assert_eq!(natives.category, Category::Once);
    assert_eq!(natives.platforms, [windows()]);
    assert!(client("mods/core.jar").platforms.is_empty());
    assert_eq!(client("mods/core.jar").hash, hash_bytes(b"core mod"));
    assert_eq!(client("mods/core.jar").size, 8);

    let java = |p| entry(&m, FileRoot::Java, p);
    for path in [
        "runtimes/java17-linux-x86_64/bin/java",
        "runtimes/java17-linux-x86_64/lib/modules",
        "runtimes/zulu17-windows-x86_64/bin/java",
    ] {
        assert_eq!(java(path).category, Category::Strict, "{path}");
        assert_eq!(java(path).group, None, "{path}");
    }
    // Each runtime directory serves exactly its own platform.
    let linux = [exact(Os::Linux, Arch::X86_64)];
    let win = [exact(Os::Windows, Arch::X86_64)];
    assert_eq!(
        java("runtimes/java17-linux-x86_64/bin/java").platforms,
        linux
    );
    assert_eq!(
        java("runtimes/java17-linux-x86_64/lib/modules").platforms,
        linux
    );
    assert_eq!(
        java("runtimes/zulu17-windows-x86_64/bin/java").platforms,
        win
    );
    // Alpha's Windows override replaces java17 there.
    assert!(!m.files.iter().any(|f| {
        f.path
            .as_str()
            .starts_with("runtimes/java17-windows-x86_64")
    }));
    #[cfg(unix)]
    {
        assert!(java("runtimes/java17-linux-x86_64/bin/java").executable);
        assert!(!java("runtimes/java17-linux-x86_64/lib/modules").executable);
        assert!(!client("mods/core.jar").executable);
    }
}

#[tokio::test]
async fn beta_shares_objects_and_has_no_alpha_extras() {
    let fx = Fixture::new();
    fx.publish().await;
    let alpha = fx.manifest("alpha");
    let beta = fx.manifest("beta");
    assert_eq!(
        entry(&beta, FileRoot::Client, "libraries/lib.jar").hash,
        entry(&alpha, FileRoot::Client, "libraries/lib.jar").hash
    );
    assert!(beta.strict.is_empty());
    assert!(beta.mod_groups.is_empty());
    // Beta uses java17 on every platform, so it lists the Windows one too.
    let java: Vec<_> = beta
        .files
        .iter()
        .filter(|f| f.root == FileRoot::Java)
        .map(|f| (f.path.as_str(), f.platforms.clone()))
        .collect();
    assert_eq!(
        java,
        [
            (
                "runtimes/java17-linux-x86_64/bin/java",
                vec![exact(Os::Linux, Arch::X86_64)]
            ),
            (
                "runtimes/java17-linux-x86_64/lib/modules",
                vec![exact(Os::Linux, Arch::X86_64)]
            ),
            (
                "runtimes/java17-windows-x86_64/bin/java",
                vec![exact(Os::Windows, Arch::X86_64)]
            ),
        ]
    );
}

#[tokio::test]
async fn second_run_uploads_nothing() {
    let fx = Fixture::new();
    fx.publish().await;
    let refs = (fx.ref_bytes("alpha"), fx.ref_bytes("beta"));
    let objects = fx.objects();

    let again = fx.publish().await;
    assert_eq!(again.uploaded, 0);
    assert!(again.skipped > 0);
    assert!(again.profiles.iter().all(|p| p.sequence == 1 && !p.changed));
    assert_eq!(refs, (fx.ref_bytes("alpha"), fx.ref_bytes("beta")));
    assert_eq!(objects, fx.objects());
}

#[tokio::test]
async fn editing_one_file_bumps_only_its_profile() {
    let fx = Fixture::new();
    fx.publish().await;
    let beta_ref = fx.ref_bytes("beta");

    fx.write("alpha/client/mods/core.jar", b"core mod v2");
    let report = fx.publish().await;

    let state: Vec<_> = report
        .profiles
        .iter()
        .map(|p| (p.id.as_str(), p.sequence, p.changed))
        .collect();
    assert_eq!(state, [("alpha", 2, true), ("beta", 1, false)]);
    // The new file, the new manifest and the new ref.
    assert_eq!(report.uploaded, 3);
    assert_eq!(fx.manifest("alpha").sequence, 2);
    assert_eq!(fx.ref_bytes("beta"), beta_ref);

    // A third run changes nothing again.
    let third = fx.publish().await;
    assert_eq!(third.uploaded, 0);
    assert!(third.profiles.iter().all(|p| !p.changed));
    assert_eq!(third.profiles[0].sequence, 2);
}

#[tokio::test]
async fn a_new_executable_bit_is_a_change() {
    let fx = Fixture::new();
    fx.publish().await;
    #[cfg(unix)]
    {
        fx.set_mode("runtimes/java17-linux-x86_64/lib/modules", 0o755);
        let report = fx.publish().await;
        // Both profiles use the Linux Java directory.
        assert!(report.profiles.iter().all(|p| p.changed && p.sequence == 2));
        assert!(
            entry(
                &fx.manifest("beta"),
                FileRoot::Java,
                "runtimes/java17-linux-x86_64/lib/modules"
            )
            .executable
        );
    }
}

#[tokio::test]
async fn tampered_objects_are_rejected() {
    let fx = Fixture::new();
    fx.publish().await;

    let (key, bytes) = fx
        .objects()
        .into_iter()
        .find(|(_, b)| b.as_slice() == b"core mod")
        .unwrap();
    let mut tampered = bytes.clone();
    tampered[0] ^= 1;
    let target = ObjectRef {
        hash: key_hash(&key),
        size: bytes.len() as u64,
    };
    assert!(matches!(
        verify_object(&tampered, &target),
        Err(VerifyError::HashMismatch)
    ));

    // A tampered manifest no longer opens with its ref.
    let mut manifest = fx.manifest_bytes("alpha");
    manifest[0] = b' ';
    assert!(fx.signed_ref("alpha").open(&manifest, &[key_pk()]).is_err());
}

fn key_pk() -> equil_format::sign::PublicKey {
    key().public_key()
}

#[tokio::test]
async fn a_corrupt_previous_manifest_stops_the_publish() {
    let fx = Fixture::new();
    fx.publish().await;
    let signed = fx.signed_ref("alpha");
    let path = fx.object_path(&equil_format::storage::object_key(&signed.hash));
    let mut bytes = fs::read(&path).unwrap();
    bytes[0] = b' ';
    fs::write(&path, bytes).unwrap();

    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::PreviousRef { .. }), "{err}");
}

#[tokio::test]
async fn an_unparsable_previous_ref_stops_the_publish() {
    let fx = Fixture::new();
    fx.publish().await;
    fs::write(fx.storage.join("profiles/alpha/current.json"), b"not json").unwrap();
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::PreviousRef { .. }), "{err}");
}

#[tokio::test]
async fn a_missing_previous_manifest_stops_the_publish() {
    let fx = Fixture::new();
    fx.publish().await;
    let signed = fx.signed_ref("alpha");
    fs::remove_file(fx.object_path(&equil_format::storage::object_key(&signed.hash))).unwrap();
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::Storage { .. }), "{err}");
}

/// Sets `test` in the profile; it is a top-level key, so it goes first.
fn set_test(fx: &Fixture, id: &str, test: bool) {
    let path = fx.path(&format!("{id}/profile.toml"));
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replace("test = true\n", "");
    let text = if test {
        format!("test = true\n{text}")
    } else {
        text
    };
    fs::write(path, text).unwrap();
}

fn test_ref_path(fx: &Fixture, id: &str) -> std::path::PathBuf {
    fx.storage.join(format!("test/profiles/{id}/current.json"))
}

fn public_ref_path(fx: &Fixture, id: &str) -> std::path::PathBuf {
    fx.storage.join(format!("profiles/{id}/current.json"))
}

fn state(report: &equil_publisher::publish::PublishReport) -> Vec<(&str, u64, bool, bool)> {
    report
        .profiles
        .iter()
        .map(|p| (p.id.as_str(), p.sequence, p.changed, p.test))
        .collect()
}

#[tokio::test]
async fn a_test_profile_has_its_ref_only_under_test() {
    let fx = Fixture::new();
    set_test(&fx, "beta", true);
    let report = fx.publish().await;

    assert_eq!(
        state(&report),
        [("alpha", 1, true, false), ("beta", 1, true, true)]
    );
    assert!(test_ref_path(&fx, "beta").is_file());
    assert!(!public_ref_path(&fx, "beta").exists());
    assert!(public_ref_path(&fx, "alpha").is_file());
    assert!(!test_ref_path(&fx, "alpha").exists());

    // The test ref opens like any other and the flag is not in the manifest.
    let signed = SignedRef::from_json(&fs::read(test_ref_path(&fx, "beta")).unwrap()).unwrap();
    let manifest =
        fs::read(fx.object_path(&equil_format::storage::object_key(&signed.hash))).unwrap();
    signed.open(&manifest, &[key_pk()]).unwrap();
    assert!(!String::from_utf8(manifest).unwrap().contains("\"test\""));

    // A second run finds the ref at the test key and changes nothing.
    let again = fx.publish().await;
    assert_eq!(again.uploaded, 0);
    assert_eq!(
        state(&again),
        [("alpha", 1, false, false), ("beta", 1, false, true)]
    );
}

#[tokio::test]
async fn switching_with_an_unchanged_manifest_moves_the_ref() {
    let fx = Fixture::new();
    fx.publish().await;
    let public_ref = fx.ref_bytes("beta");
    let objects = fx.objects();

    set_test(&fx, "beta", true);
    let report = fx.publish().await;
    assert_eq!(
        state(&report),
        [("alpha", 1, false, false), ("beta", 1, true, true)]
    );
    // Same ref bytes at the new key, the old key is gone, no new object.
    assert_eq!(fs::read(test_ref_path(&fx, "beta")).unwrap(), public_ref);
    assert!(!public_ref_path(&fx, "beta").exists());
    assert_eq!(fx.objects(), objects);
    assert_eq!(report.uploaded, 1);

    // And back again.
    set_test(&fx, "beta", false);
    let back = fx.publish().await;
    assert_eq!(state(&back)[1], ("beta", 1, true, false));
    assert_eq!(fx.ref_bytes("beta"), public_ref);
    assert!(!test_ref_path(&fx, "beta").exists());
}

#[tokio::test]
async fn switching_with_a_change_continues_the_sequence() {
    let fx = Fixture::new();
    fx.publish().await;

    set_test(&fx, "beta", true);
    fx.write("beta/client/config/beta.txt", b"beta v2");
    let report = fx.publish().await;
    assert_eq!(state(&report)[1], ("beta", 2, true, true));
    assert!(!public_ref_path(&fx, "beta").exists());
    let signed = SignedRef::from_json(&fs::read(test_ref_path(&fx, "beta")).unwrap()).unwrap();
    let manifest =
        fs::read(fx.object_path(&equil_format::storage::object_key(&signed.hash))).unwrap();
    assert_eq!(Manifest::from_json(&manifest).unwrap().sequence, 2);
}

#[tokio::test]
async fn with_both_refs_present_the_higher_sequence_wins() {
    let fx = Fixture::new();
    fx.publish().await;
    let old_ref = fx.ref_bytes("beta");

    // A newer manifest at the public key, then a crashed switch to test:
    // the test key still holds sequence 1.
    fx.write("beta/client/config/beta.txt", b"beta v2");
    fx.publish().await;
    let new_ref = fx.ref_bytes("beta");
    fs::create_dir_all(test_ref_path(&fx, "beta").parent().unwrap()).unwrap();
    fs::write(test_ref_path(&fx, "beta"), &old_ref).unwrap();

    set_test(&fx, "beta", true);
    let report = fx.publish().await;
    assert_eq!(state(&report)[1], ("beta", 2, true, true));
    assert_eq!(fs::read(test_ref_path(&fx, "beta")).unwrap(), new_ref);
    assert!(!public_ref_path(&fx, "beta").exists());

    // The stale ref at the other key goes even when the target is newer.
    fs::create_dir_all(public_ref_path(&fx, "beta").parent().unwrap()).unwrap();
    fs::write(public_ref_path(&fx, "beta"), &old_ref).unwrap();
    let again = fx.publish().await;
    assert_eq!(state(&again)[1], ("beta", 2, false, true));
    assert_eq!(fs::read(test_ref_path(&fx, "beta")).unwrap(), new_ref);
    assert!(!public_ref_path(&fx, "beta").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_is_an_error() {
    let fx = Fixture::new();
    std::os::unix::fs::symlink("core.jar", fx.path("alpha/client/mods/link.jar")).unwrap();
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::Symlink(_)), "{err}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_in_the_java_dir_is_an_error() {
    let fx = Fixture::new();
    std::os::unix::fs::symlink("java", fx.path("runtimes/java17-linux-x86_64/bin/jre")).unwrap();
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::Symlink(_)), "{err}");
}

#[tokio::test]
async fn profile_ids_differing_only_in_case_collide() {
    let fx = Fixture::new();
    let toml = fs::read(fx.path("alpha/profile.toml")).unwrap();
    fx.write("Main/profile.toml", &toml);
    fx.write("main/profile.toml", &toml);
    // A case-insensitive file system folds the two directories into one.
    let names = fs::read_dir(fx.path(""))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.eq_ignore_ascii_case("main"))
        .count();
    if names < 2 {
        return;
    }
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    let PublishError::ProfileIdCollision { first, second } = &err else {
        panic!("{err}");
    };
    assert_eq!((first.as_str(), second.as_str()), ("Main", "main"));
}

#[tokio::test]
async fn a_file_in_two_mod_groups_is_an_error() {
    let fx = Fixture::new();
    let toml = fs::read_to_string(fx.path("alpha/profile.toml")).unwrap();
    let toml =
        format!("{toml}\n[[mod_groups]]\nid = \"extras\"\nname = \"Extras\"\nfiles = [\"mods\"]\n");
    fx.write("alpha/profile.toml", toml.as_bytes());
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::FileInTwoGroups { .. }), "{err}");
}

#[tokio::test]
async fn missing_runtime_dirs_are_skipped() {
    let fx = Fixture::new();
    fs::remove_dir_all(fx.path("runtimes/zulu17-windows-x86_64")).unwrap();
    fx.publish().await;
    let m = fx.manifest("alpha");
    assert!(m.files.iter().all(|f| f.root != FileRoot::Java
        || f.path.as_str().starts_with("runtimes/java17-linux-x86_64/")));
}

#[tokio::test]
async fn a_profile_without_any_runtime_dir_publishes() {
    let fx = Fixture::new();
    fs::remove_dir_all(fx.path("runtimes")).unwrap();
    fx.publish().await;
    for id in ["alpha", "beta"] {
        assert!(
            fx.manifest(id)
                .files
                .iter()
                .all(|f| f.root == FileRoot::Client)
        );
    }
}

#[tokio::test]
async fn a_runtime_path_that_is_a_file_is_an_error() {
    let fx = Fixture::new();
    fs::remove_dir_all(fx.path("runtimes/zulu17-windows-x86_64")).unwrap();
    fx.write("runtimes/zulu17-windows-x86_64", b"not a directory");
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::BadPath { .. }), "{err}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_runtime_dir_symlink_is_an_error() {
    let fx = Fixture::new();
    fs::remove_dir_all(fx.path("runtimes/zulu17-windows-x86_64")).unwrap();
    std::os::unix::fs::symlink(
        "java17-windows-x86_64",
        fx.path("runtimes/zulu17-windows-x86_64"),
    )
    .unwrap();
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::Symlink(_)), "{err}");
}

#[tokio::test]
async fn a_java_override_without_top_level_java_is_an_error() {
    let fx = Fixture::new();
    let toml = fs::read_to_string(fx.path("alpha/profile.toml")).unwrap();
    let toml = toml.replace(
        "[java]\ndir = \"runtimes/java17\"\nexecutable = \"bin/java\"\n",
        "",
    );
    assert!(!toml.contains("executable"));
    fx.write("alpha/profile.toml", toml.as_bytes());
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(
        matches!(&err, PublishError::Profile { dir, reason } if dir == "alpha" && reason.contains("top-level")),
        "{err}"
    );
}

#[tokio::test]
async fn a_java_dir_inside_a_client_is_an_error() {
    let fx = Fixture::new();
    fx.write("beta/client/jre/bin/java", b"java");
    let toml = fs::read_to_string(fx.path("alpha/profile.toml")).unwrap();
    let toml = toml.replace("runtimes/java17", "beta/client/jre");
    fx.write("alpha/profile.toml", toml.as_bytes());
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::JavaDirInClient { .. }), "{err}");
}

#[tokio::test]
async fn an_empty_repo_is_an_error() {
    let fx = Fixture::new();
    let empty = fx.path("runtimes");
    let options = equil_publisher::publish::PublishOptions::new(empty, key());
    let err = publish(fx.store(), &options).await.unwrap_err();
    assert!(matches!(err, PublishError::NoProfiles(_)), "{err}");
}

#[tokio::test]
async fn a_bad_profile_file_is_an_error() {
    let fx = Fixture::new();
    fx.write("beta/profile.toml", b"main_class = \"x\"\nbogus = 1\n");
    let err = publish(fx.store(), &fx.options()).await.unwrap_err();
    assert!(matches!(err, PublishError::Profile { .. }), "{err}");
    // Nothing was written before the error.
    assert!(!fx.storage.join("profiles").exists());
}

#[tokio::test]
async fn a_failed_publish_leaves_the_old_refs() {
    let fx = Fixture::new();
    fx.publish().await;
    let before = fx.ref_bytes("alpha");
    fx.write("alpha/client/mods/core.jar", b"core mod v2");
    fx.write("beta/profile.toml", b"main_class = \"x\"\nbogus = 1\n");
    assert!(publish(fx.store(), &fx.options()).await.is_err());
    assert_eq!(fx.ref_bytes("alpha"), before);
}

#[tokio::test]
async fn large_files_are_streamed_intact() {
    let fx = Fixture::new();
    let big: Vec<u8> = (0..20_000_000u32).map(|i| (i % 251) as u8).collect();
    fx.write("alpha/client/mods/big.jar", &big);
    fx.publish().await;
    let stored =
        fs::read(fx.object_path(&equil_format::storage::object_key(&hash_bytes(&big)))).unwrap();
    assert_eq!(stored, big);
}

#[test]
fn keygen_round_trips_and_never_overwrites() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sign.key");
    let public = generate_key_file(&path).unwrap();

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.ends_with('\n'));
    assert_eq!(text.lines().count(), 1);
    let loaded = load_signing_key(Some(&path), None).unwrap();
    assert_eq!(loaded.public_key(), public);
    assert_eq!(loaded.to_base64(), text.trim_end());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let err = generate_key_file(&path).unwrap_err();
    assert!(matches!(err, KeyError::Exists(_)), "{err}");
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
}

#[test]
fn signing_key_sources() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sign.key");
    let from_file = generate_key_file(&path).unwrap();

    let env_key = key();
    let from_env = load_signing_key(None, Some(&env_key.to_base64())).unwrap();
    assert_eq!(from_env.public_key(), env_key.public_key());

    // The file wins over the environment.
    let both = load_signing_key(Some(&path), Some(&env_key.to_base64())).unwrap();
    assert_eq!(both.public_key(), from_file);

    assert!(matches!(
        load_signing_key(None, None),
        Err(KeyError::Missing)
    ));
    assert!(matches!(
        load_signing_key(None, Some("not a key")),
        Err(KeyError::Invalid(_))
    ));
    assert!(matches!(
        load_signing_key(Some(&dir.path().join("absent")), None),
        Err(KeyError::Read { .. })
    ));
}

#[tokio::test]
async fn storage_targets() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a/b/storage");
    let store = open_store(nested.to_str().unwrap()).unwrap();
    assert!(nested.is_dir());
    drop(store);

    assert!(matches!(
        open_store("s3://"),
        Err(StorageError::InvalidTarget { .. })
    ));
}
