//! The update check: `GET /meta`, the signed release and the comparison with the installed launcher.

use std::path::{Component, Path};

use equil_api::client::{ApiClient, ClientError};
use equil_format::FormatError;
use equil_format::platform::Platform;
use equil_format::release::{Artifact, ArtifactKind, ReleaseError, ReleaseManifest};
use equil_format::signed_ref::SignedRef;
use reqwest::Url;

use crate::config::Config;
use crate::fetch::{FetchError, Fetcher};
use crate::model::Failure;

/// A release manifest is a short list; this is a generous ceiling for the
/// size an (already signed) ref may announce.
const MAX_MANIFEST_SIZE: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum CheckError {
    #[error("backend: {0}")]
    Backend(#[from] ClientError),
    #[error("the backend announced no launcher release")]
    NoLauncher,
    #[error("download failed: {0}")]
    Fetch(#[from] FetchError),
    #[error("the release ref is malformed: {0}")]
    Ref(#[from] FormatError),
    #[error(transparent)]
    Release(#[from] ReleaseError),
    #[error("the release is build {build}, the backend requires build {required}")]
    BuildMismatch { build: i64, required: i64 },
    #[error("release sequence {got} is below the saved sequence {saved}")]
    Rollback { saved: u64, got: u64 },
    #[error("the release has no {kind} artifact for {platform}")]
    MissingArtifact {
        kind: ArtifactKind,
        platform: Platform,
    },
    #[error("artifact file name {0:?} is not a single plain file name")]
    BadFileName(String),
}

impl CheckError {
    /// Damaged when the bytes do not match what was signed; Unavailable when
    /// the release could not be reached or does not fit this launcher.
    pub fn failure(&self) -> Failure {
        match self {
            Self::Fetch(e) if e.is_damage() => Failure::Damaged,
            Self::Ref(_) | Self::Release(_) | Self::Rollback { .. } | Self::BadFileName(_) => {
                Failure::Damaged
            }
            Self::Backend(_)
            | Self::NoLauncher
            | Self::Fetch(_)
            | Self::BuildMismatch { .. }
            | Self::MissingArtifact { .. } => Failure::Unavailable,
        }
    }
}

/// A verified launcher release, with the exact bytes that were verified.
#[derive(Debug, Clone)]
pub struct Release {
    pub ref_bytes: Vec<u8>,
    pub manifest_bytes: Vec<u8>,
    pub manifest: ReleaseManifest,
    pub storages: Vec<Url>,
}

impl Release {
    /// The artifact of `kind` for `platform`, with a safe file name.
    pub fn artifact(
        &self,
        kind: ArtifactKind,
        platform: Platform,
    ) -> Result<&Artifact, CheckError> {
        let artifact = self
            .manifest
            .artifact(kind, platform)
            .ok_or(CheckError::MissingArtifact { kind, platform })?;
        if !is_plain_file_name(&artifact.file_name) {
            return Err(CheckError::BadFileName(artifact.file_name.clone()));
        }
        Ok(artifact)
    }
}

/// One normal path component, on every OS: no separators, no `:` (a drive
/// prefix on Windows), no `.`/`..`.
pub(crate) fn is_plain_file_name(name: &str) -> bool {
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        return false;
    }
    let mut components = Path::new(name).components();
    matches!(
        (components.next(), components.next()),
        (Some(Component::Normal(n)), None) if n == name
    )
}

/// Fetches and verifies the release the backend announces. Nothing is
/// returned unless the signature, the build and the sequence all hold.
pub async fn fetch_release(
    config: &Config,
    saved_sequence: Option<u64>,
) -> Result<Release, CheckError> {
    let meta = ApiClient::new(config.backend_url.clone())?.meta().await?;
    let launcher = meta.launcher.ok_or(CheckError::NoLauncher)?;
    let fetcher = Fetcher::new(meta.storage.clone());

    let ref_bytes = fetcher.fetch_ref(&launcher.release_url).await?;
    let signed = SignedRef::from_json(&ref_bytes)?;
    if signed.size > MAX_MANIFEST_SIZE {
        return Err(FetchError::TooLarge {
            limit: MAX_MANIFEST_SIZE,
        }
        .into());
    }
    let manifest_bytes = fetcher.fetch_object(&signed.hash, signed.size).await?;
    let manifest = ReleaseManifest::open(&signed, &manifest_bytes, &config.public_keys)?;

    if manifest.build != launcher.required_build {
        return Err(CheckError::BuildMismatch {
            build: manifest.build,
            required: launcher.required_build,
        });
    }
    if let Some(saved) = saved_sequence
        && manifest.sequence < saved
    {
        return Err(CheckError::Rollback {
            saved,
            got: manifest.sequence,
        });
    }
    Ok(Release {
        ref_bytes,
        manifest_bytes,
        manifest,
        storages: meta.storage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{self as ts, TestServer};
    use equil_format::platform::{Arch, Os};

    const PLATFORM: Platform = Platform::new(Os::Linux, Arch::X86_64);

    fn config(server: &TestServer) -> Config {
        Config::parse(
            None,
            Some(server.url().as_str()),
            Some(&ts::key().public_key().to_string()),
            None,
        )
        .unwrap()
    }

    fn manifest(build: i64, sequence: u64, file_name: &str) -> ReleaseManifest {
        ReleaseManifest::new(
            build,
            sequence,
            vec![ts::artifact(
                ArtifactKind::Launcher,
                PLATFORM,
                file_name,
                b"launcher bytes",
            )],
        )
    }

    /// One server that is both backend and storage, with `manifest` published.
    async fn published(manifest: &ReleaseManifest, required_build: i64) -> TestServer {
        let server = TestServer::start().await;
        let ref_url = ts::publish(&server, &ts::key(), manifest);
        server.set_meta(&ts::meta_json(
            &[server.url()],
            Some((required_build, &ref_url)),
        ));
        server
    }

    #[tokio::test]
    async fn verified_release() {
        let m = manifest(5, 3, "launcher");
        let server = published(&m, 5).await;
        let release = fetch_release(&config(&server), Some(3)).await.unwrap();
        assert_eq!(release.manifest, m);
        assert_eq!(release.manifest_bytes, m.to_json());
        assert!(!release.ref_bytes.is_empty());
        assert_eq!(release.storages, vec![server.url()]);
        let artifact = release.artifact(ArtifactKind::Launcher, PLATFORM).unwrap();
        assert_eq!(artifact.file_name, "launcher");
        assert_eq!(artifact.size, 14);
    }

    #[tokio::test]
    async fn no_saved_sequence_and_higher_sequence_pass() {
        let m = manifest(5, 9, "launcher");
        let server = published(&m, 5).await;
        fetch_release(&config(&server), None).await.unwrap();
        fetch_release(&config(&server), Some(2)).await.unwrap();
    }

    #[tokio::test]
    async fn tampered_manifest_is_damaged() {
        let m = manifest(5, 3, "launcher");
        let server = published(&m, 5).await;
        let hash = equil_format::hash::hash_bytes(&m.to_json());
        server.put(&equil_format::storage::object_key(&hash), b"{}".to_vec());
        let err = fetch_release(&config(&server), None).await.unwrap_err();
        assert!(matches!(err, CheckError::Fetch(_)), "{err}");
        assert_eq!(err.failure(), Failure::Damaged);
    }

    #[tokio::test]
    async fn untrusted_key_is_damaged() {
        let m = manifest(5, 3, "launcher");
        let server = TestServer::start().await;
        let ref_url = ts::publish(&server, &ts::other_key(), &m);
        server.set_meta(&ts::meta_json(&[server.url()], Some((5, &ref_url))));
        let err = fetch_release(&config(&server), None).await.unwrap_err();
        assert!(matches!(err, CheckError::Release(_)), "{err}");
        assert_eq!(err.failure(), Failure::Damaged);
    }

    #[tokio::test]
    async fn build_other_than_required_is_rejected() {
        let m = manifest(5, 3, "launcher");
        let server = published(&m, 6).await;
        let err = fetch_release(&config(&server), None).await.unwrap_err();
        assert!(
            matches!(
                err,
                CheckError::BuildMismatch {
                    build: 5,
                    required: 6
                }
            ),
            "{err}"
        );
        assert_eq!(err.failure(), Failure::Unavailable);
    }

    #[tokio::test]
    async fn rollback_is_damaged() {
        let m = manifest(5, 3, "launcher");
        let server = published(&m, 5).await;
        let err = fetch_release(&config(&server), Some(4)).await.unwrap_err();
        assert!(
            matches!(err, CheckError::Rollback { saved: 4, got: 3 }),
            "{err}"
        );
        assert_eq!(err.failure(), Failure::Damaged);
    }

    #[tokio::test]
    async fn meta_without_launcher_is_an_error() {
        let server = TestServer::start().await;
        server.set_meta(&ts::meta_json(&[server.url()], None));
        let err = fetch_release(&config(&server), None).await.unwrap_err();
        assert!(matches!(err, CheckError::NoLauncher), "{err}");
        assert_eq!(err.failure(), Failure::Unavailable);
    }

    #[tokio::test]
    async fn unreachable_backend_is_unavailable() {
        let server = TestServer::start().await;
        let cfg = config(&server);
        server.fail("/meta");
        let err = fetch_release(&cfg, None).await.unwrap_err();
        assert!(matches!(err, CheckError::Backend(_)), "{err}");
        assert_eq!(err.failure(), Failure::Unavailable);
    }

    #[tokio::test]
    async fn missing_artifact() {
        let m = manifest(5, 3, "launcher");
        let server = published(&m, 5).await;
        let release = fetch_release(&config(&server), None).await.unwrap();
        let err = release
            .artifact(ArtifactKind::LauncherAppimage, PLATFORM)
            .unwrap_err();
        assert!(matches!(err, CheckError::MissingArtifact { .. }), "{err}");
        assert_eq!(err.failure(), Failure::Unavailable);
        let other = Platform::new(Os::Windows, Arch::Arm64);
        assert!(release.artifact(ArtifactKind::Launcher, other).is_err());
    }

    #[tokio::test]
    async fn bad_file_names_are_rejected() {
        for name in [
            "",
            ".",
            "..",
            "../launcher",
            "a/b",
            "/abs",
            "a\\b",
            "C:\\x",
            "C:evil",
        ] {
            let m = manifest(5, 3, name);
            let server = published(&m, 5).await;
            let release = fetch_release(&config(&server), None).await.unwrap();
            let err = release
                .artifact(ArtifactKind::Launcher, PLATFORM)
                .unwrap_err();
            assert!(matches!(err, CheckError::BadFileName(_)), "{name:?}: {err}");
            assert_eq!(err.failure(), Failure::Damaged);
        }
        for name in ["launcher", "launcher.exe", "My Launcher-1.2.AppImage"] {
            let m = manifest(5, 3, name);
            let server = published(&m, 5).await;
            let release = fetch_release(&config(&server), None).await.unwrap();
            release.artifact(ArtifactKind::Launcher, PLATFORM).unwrap();
        }
    }
}
