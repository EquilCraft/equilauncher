//! Publishing a launcher release: hash the artifacts, upload what is missing,
//! sign the release manifest, switch `launcher/current.json` last.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use equil_format::hash::{Blake3Hash, hash_bytes, hash_file};
use equil_format::manifest::ObjectRef;
use equil_format::platform::{Arch, Os, Platform};
use equil_format::release::{Artifact, ArtifactKind, ReleaseManifest};
use equil_format::sign::SecretKey;
use equil_format::signed_ref::{SignedRef, verify_object};
use equil_format::storage::{RELEASE_REF_KEY, object_key};
use object_store::ObjectStore;

use super::upload::{Counts, Source, Upload, upload_objects};
use super::{PublishError, get_bytes, put_bytes};

#[derive(Debug, thiserror::Error)]
#[error("`{spec}` is not `<kind>:<os>:<arch>=<path>`: {reason}")]
pub struct ParseArtifactSpecError {
    spec: String,
    reason: String,
}

/// One file of the release: `<kind>:<os>:<arch>=<path>` on the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactSpec {
    pub kind: ArtifactKind,
    pub platform: Platform,
    pub path: PathBuf,
}

impl FromStr for ArtifactSpec {
    type Err = ParseArtifactSpecError;

    /// Splits at the first `=`, so the path may contain one.
    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let bad = |reason: String| ParseArtifactSpecError {
            spec: spec.to_owned(),
            reason,
        };
        let (head, path) = spec
            .split_once('=')
            .ok_or_else(|| bad("there is no `=`".to_owned()))?;
        if path.is_empty() {
            return Err(bad("the path is empty".to_owned()));
        }
        let parts: Vec<&str> = head.split(':').collect();
        let [kind, os, arch] = parts[..] else {
            return Err(bad("expected three `:`-separated names".to_owned()));
        };
        let kind: ArtifactKind = kind.parse().map_err(|e| bad(format!("{e}")))?;
        let os: Os = os.parse().map_err(|e| bad(format!("{e}")))?;
        let arch: Arch = arch.parse().map_err(|e| bad(format!("{e}")))?;
        Ok(Self {
            kind,
            platform: Platform::new(os, arch),
            path: PathBuf::from(path),
        })
    }
}

#[derive(Debug, Clone)]
pub struct ReleaseOptions {
    /// The project's build number; any value is accepted.
    pub build: i64,
    pub artifacts: Vec<ArtifactSpec>,
    pub signing_key: SecretKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseReport {
    pub build: i64,
    pub sequence: u64,
    /// This run wrote a new manifest and switched the ref.
    pub changed: bool,
    /// Objects, the manifest and the ref written versus already present.
    pub uploaded: usize,
    pub skipped: usize,
}

/// An artifact whose file has been read and hashed.
struct Hashed {
    spec: ArtifactSpec,
    file_name: String,
    hash: Blake3Hash,
    size: u64,
}

impl Hashed {
    fn artifact(&self) -> Artifact {
        Artifact {
            kind: self.spec.kind,
            os: self.spec.platform.os,
            arch: self.spec.platform.arch,
            file_name: self.file_name.clone(),
            hash: self.hash,
            size: self.size,
        }
    }
}

/// Publishes one release into `store`.
///
/// Every file is hashed on every run. Order: artifact objects, the manifest
/// object, then the ref, which is the atomic switch. The sequence is 1 for a
/// first release; otherwise the manifest is built with the previous sequence,
/// and equal bytes write nothing while different bytes get previous + 1.
pub async fn publish_release(
    store: Arc<dyn ObjectStore>,
    options: &ReleaseOptions,
) -> Result<ReleaseReport, PublishError> {
    check_specs(&options.artifacts)?;
    let specs = options.artifacts.clone();
    let hashed = tokio::task::spawn_blocking(move || hash_artifacts(specs)).await??;

    let build = |sequence: u64| {
        let artifacts = hashed.iter().map(Hashed::artifact).collect();
        ReleaseManifest::new(options.build, sequence, artifacts).to_json()
    };
    let previous = read_previous(store.as_ref()).await?;
    let (sequence, manifest) = match previous {
        None => (1, Some(build(1))),
        Some(prev) if build(prev.sequence) == prev.manifest => (prev.sequence, None),
        Some(prev) => {
            let next = prev
                .sequence
                .checked_add(1)
                .ok_or(PublishError::ReleaseSequenceOverflow)?;
            (next, Some(build(next)))
        }
    };

    let uploads = hashed
        .into_iter()
        .map(|h| Upload {
            hash: h.hash,
            size: h.size,
            source: Source::File(h.spec.path),
        })
        .collect();
    let mut counts = upload_objects(store.as_ref(), uploads).await?;

    let Some(manifest) = manifest else {
        // The manifest and the ref are both already in place.
        counts.skipped += 2;
        tracing::info!(sequence, "release unchanged");
        return Ok(report(options.build, sequence, false, &counts));
    };
    let manifest_upload = Upload {
        hash: hash_bytes(&manifest),
        size: manifest.len() as u64,
        source: Source::Bytes(manifest.clone()),
    };
    let manifest_counts = upload_objects(store.as_ref(), vec![manifest_upload]).await?;
    counts.uploaded += manifest_counts.uploaded;
    counts.skipped += manifest_counts.skipped;

    let signed = SignedRef::create(&manifest, &options.signing_key);
    put_bytes(store.as_ref(), RELEASE_REF_KEY, signed.to_json()).await?;
    counts.uploaded += 1;
    tracing::info!(sequence, "release published");
    Ok(report(options.build, sequence, true, &counts))
}

fn report(build: i64, sequence: u64, changed: bool, counts: &Counts) -> ReleaseReport {
    ReleaseReport {
        build,
        sequence,
        changed,
        uploaded: counts.uploaded,
        skipped: counts.skipped,
    }
}

/// Rejects an empty list and two artifacts for the same kind and platform.
fn check_specs(specs: &[ArtifactSpec]) -> Result<(), PublishError> {
    if specs.is_empty() {
        return Err(PublishError::NoArtifacts);
    }
    let mut seen = BTreeSet::new();
    for spec in specs {
        let key = (
            spec.kind.as_str(),
            spec.platform.os.as_str(),
            spec.platform.arch.as_str(),
        );
        if !seen.insert(key) {
            return Err(PublishError::DuplicateArtifact {
                kind: spec.kind,
                platform: spec.platform,
            });
        }
    }
    Ok(())
}

/// Hashes every file and sorts the result by kind, os and arch wire names.
fn hash_artifacts(specs: Vec<ArtifactSpec>) -> Result<Vec<Hashed>, PublishError> {
    let mut out = Vec::with_capacity(specs.len());
    for spec in specs {
        let bad = |reason: &str| PublishError::BadPath {
            path: spec.path.clone(),
            reason: reason.to_owned(),
        };
        let meta = fs::metadata(&spec.path).map_err(|source| PublishError::Io {
            path: spec.path.clone(),
            source,
        })?;
        if !meta.is_file() {
            return Err(bad("an artifact must be a regular file"));
        }
        let file_name = spec
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| bad("the file name is not valid UTF-8"))?
            .to_owned();
        let (hash, size) = hash_file(&spec.path).map_err(|source| PublishError::Io {
            path: spec.path.clone(),
            source,
        })?;
        out.push(Hashed {
            spec,
            file_name,
            hash,
            size,
        });
    }
    out.sort_by_key(|h| {
        (
            h.spec.kind.as_str(),
            h.spec.platform.os.as_str(),
            h.spec.platform.arch.as_str(),
        )
    });
    Ok(out)
}

struct Previous {
    sequence: u64,
    manifest: Vec<u8>,
}

/// The current release, or `None` before the first publication. A ref that
/// exists but cannot be followed is an error: guessing a sequence could roll
/// players back.
async fn read_previous(store: &dyn ObjectStore) -> Result<Option<Previous>, PublishError> {
    let unreadable = |reason: String| PublishError::PreviousRelease(reason);
    let ref_bytes = match get_bytes(store, RELEASE_REF_KEY).await {
        Ok(bytes) => bytes,
        Err(PublishError::Storage {
            source: object_store::Error::NotFound { .. },
            ..
        }) => return Ok(None),
        Err(e) => return Err(e),
    };
    let signed = SignedRef::from_json(&ref_bytes).map_err(|e| unreadable(e.to_string()))?;
    let manifest = get_bytes(store, &object_key(&signed.hash)).await?;
    let target = ObjectRef {
        hash: signed.hash,
        size: signed.size,
    };
    verify_object(&manifest, &target).map_err(|e| unreadable(format!("manifest object: {e}")))?;
    let parsed = ReleaseManifest::from_json(&manifest)
        .map_err(|e| unreadable(format!("manifest object: {e}")))?;
    Ok(Some(Previous {
        sequence: parsed.sequence,
        manifest,
    }))
}
