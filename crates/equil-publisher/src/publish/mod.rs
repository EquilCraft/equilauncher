//! Publishing a client repository: hash everything, upload what is missing,
//! switch the signed refs last.

mod config;
mod mojang;
mod release;
mod repo;
mod upload;
mod webhook;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use equil_format::manifest::{AssetsRef, ObjectRef};
use equil_format::paths::ProfileId;
use equil_format::sign::SecretKey;
use equil_format::signed_ref::{SignedRef, verify_object};
use equil_format::storage::{object_key, ref_key};
use object_store::path::Path as StorePath;
use object_store::{ObjectStore, ObjectStoreExt, PutPayload};
use serde::Deserialize;
use url::Url;

pub use mojang::MojangUrls;
pub use release::{
    ArtifactSpec, ParseArtifactSpecError, ReleaseOptions, ReleaseReport, publish_release,
};

use repo::{ProfileBuild, scan};
use upload::{Counts, Source, Upload, upload_objects};

#[derive(Debug, thiserror::Error)]
pub enum PublishError {
    #[error("no profiles found: expected `<id>/profile.toml` in {}", .0.display())]
    NoProfiles(PathBuf),
    #[error("profiles `{first}` and `{second}` differ only in letter case")]
    ProfileIdCollision { first: ProfileId, second: ProfileId },
    #[error("{}: {reason}", path.display())]
    BadPath { path: PathBuf, reason: String },
    #[error("profile `{dir}`: {reason}")]
    Profile { dir: String, reason: String },
    #[error("{}: {reason}", path.display())]
    Config { path: PathBuf, reason: String },
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{}: {source}", path.display())]
    Walk {
        path: PathBuf,
        #[source]
        source: walkdir::Error,
    },
    #[error("{} is a symbolic link; links are not published", .0.display())]
    Symlink(PathBuf),
    #[error("{} is not a regular file", .0.display())]
    SpecialFile(PathBuf),
    #[error("profile `{profile}`: Java directory `{dir}` overlaps the client directory `{client}`")]
    JavaDirInClient {
        profile: ProfileId,
        dir: String,
        client: String,
    },
    #[error("profile `{profile}`: `{path}` belongs to mod groups `{first}` and `{second}`")]
    FileInTwoGroups {
        profile: ProfileId,
        path: String,
        first: String,
        second: String,
    },
    #[error("{} changed while it was being published", .0.display())]
    ChangedWhileUploading(PathBuf),
    #[error("profile `{profile}`: the previous publication is unreadable: {reason}")]
    PreviousRef { profile: ProfileId, reason: String },
    #[error("profile `{0}`: the manifest sequence cannot be increased")]
    SequenceOverflow(ProfileId),
    #[error("a release needs at least one artifact")]
    NoArtifacts,
    #[error("two artifacts for `{kind}` on {platform}")]
    DuplicateArtifact {
        kind: equil_format::release::ArtifactKind,
        platform: equil_format::platform::Platform,
    },
    #[error("the previous release is unreadable: {0}")]
    PreviousRelease(String),
    #[error("the release sequence cannot be increased")]
    ReleaseSequenceOverflow,
    #[error("storage `{key}`: {source}")]
    Storage {
        key: String,
        #[source]
        source: object_store::Error,
    },
    #[error("Minecraft version `{0}` is not listed in Mojang's version manifest")]
    MinecraftVersionNotFound(String),
    #[error("the version JSON of Minecraft `{0}` has no `assetIndex`")]
    NoAssetIndex(String),
    #[error("asset index `{index_id}` is unusable: {reason}")]
    AssetIndex { index_id: String, reason: String },
    #[error("`{0}` is not a SHA-1 asset hash")]
    BadAssetHash(String),
    #[error("asset {sha1} has {actual} bytes, the index says {expected}")]
    AssetSize {
        sha1: String,
        expected: u64,
        actual: u64,
    },
    #[error("cannot fetch {url}: {reason}")]
    Download { url: String, reason: String },
    #[error("{url}: unexpected JSON: {reason}")]
    MojangJson { url: String, reason: String },
    #[error("cannot build the HTTP client: {0}")]
    HttpClient(String),
    #[error("the webhook failed (the profiles are already published): {0}")]
    Webhook(String),
    #[error("a blocking task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

#[derive(Debug, Clone)]
pub struct PublishOptions {
    pub repo: PathBuf,
    pub signing_key: SecretKey,
    pub mojang: MojangUrls,
    /// POSTed once after every ref is written.
    pub webhook: Option<Url>,
}

impl PublishOptions {
    /// The real Mojang servers and no webhook.
    pub fn new(repo: PathBuf, signing_key: SecretKey) -> Self {
        Self {
            repo,
            signing_key,
            mojang: MojangUrls::default(),
            webhook: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileReport {
    pub id: ProfileId,
    pub sequence: u64,
    /// This run wrote the profile's ref: a new manifest, or a switch between
    /// the public and the test key.
    pub changed: bool,
    /// The ref sits under `test/`.
    pub test: bool,
}

/// Objects, manifests and refs written (`uploaded`) versus already present.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PublishReport {
    pub uploaded: usize,
    pub skipped: usize,
    pub profiles: Vec<ProfileReport>,
}

impl PublishReport {
    fn add(&mut self, counts: Counts) {
        self.uploaded += counts.uploaded;
        self.skipped += counts.skipped;
    }
}

/// What to write for one profile.
struct Plan {
    id: ProfileId,
    sequence: u64,
    /// `None` when the previous manifest is still current.
    manifest: Option<Vec<u8>>,
    /// The ref belongs under `test/`.
    test: bool,
    /// The unchanged manifest's ref bytes, to copy to the target key when the
    /// ref sits at the other one.
    carry: Option<Vec<u8>>,
    /// The other key holds a ref that must go once the target is in place.
    stale: bool,
}

/// Publishes every profile of the repository into `store`.
///
/// Every file is hashed on every run. Order: file objects, Mojang asset
/// objects, manifest objects, refs, webhook; a ref is the atomic switch, so
/// readers never see a half-published profile. A failing webhook is an error
/// although the refs are already switched.
pub async fn publish(
    store: Arc<dyn ObjectStore>,
    options: &PublishOptions,
) -> Result<PublishReport, PublishError> {
    let repo = options.repo.clone();
    let scanned = tokio::task::spawn_blocking(move || scan(&repo)).await??;

    let mut report = PublishReport::default();
    report.add(upload_objects(store.as_ref(), scanned.objects).await?);

    let versions: BTreeSet<String> = scanned
        .profiles
        .iter()
        .filter_map(|p| p.minecraft_version().map(str::to_owned))
        .collect();
    let mut assets: HashMap<String, AssetsRef> = HashMap::new();
    if !versions.is_empty() {
        let (refs, counts) =
            mojang::publish_assets(store.as_ref(), &options.mojang, &versions).await?;
        assets = refs;
        report.add(counts);
    }

    let mut plans = Vec::with_capacity(scanned.profiles.len());
    for build in &scanned.profiles {
        let assets = build
            .minecraft_version()
            .and_then(|v| assets.get(v))
            .cloned();
        plans.push(plan_profile(store.as_ref(), build, assets).await?);
    }

    let manifests: Vec<Upload> = plans
        .iter()
        .filter_map(|plan| plan.manifest.as_deref())
        .map(|bytes| Upload {
            hash: equil_format::hash::hash_bytes(bytes),
            size: bytes.len() as u64,
            source: Source::Bytes(bytes.to_vec()),
        })
        .collect();
    report.add(upload_objects(store.as_ref(), manifests).await?);

    for plan in &plans {
        let target = ref_key(&plan.id, plan.test);
        let changed = match (&plan.manifest, &plan.carry) {
            (Some(bytes), _) => {
                let signed = SignedRef::create(bytes, &options.signing_key);
                put_bytes(store.as_ref(), &target, signed.to_json()).await?;
                report.uploaded += 1;
                tracing::info!(profile = %plan.id, sequence = plan.sequence, "published");
                true
            }
            (None, Some(ref_bytes)) => {
                // The manifest is in place; only the ref moves.
                put_bytes(store.as_ref(), &target, ref_bytes.clone()).await?;
                report.uploaded += 1;
                report.skipped += 1;
                tracing::info!(profile = %plan.id, sequence = plan.sequence, "ref moved");
                true
            }
            (None, None) => {
                // Manifest and ref are both already in place.
                report.skipped += 2;
                tracing::info!(profile = %plan.id, sequence = plan.sequence, "unchanged");
                false
            }
        };
        // Only after the put: a crash in between leaves two refs, and the
        // next run keeps the newer one.
        if plan.stale {
            delete_key(store.as_ref(), &ref_key(&plan.id, !plan.test)).await?;
        }
        report.profiles.push(ProfileReport {
            id: plan.id.clone(),
            sequence: plan.sequence,
            changed,
            test: plan.test,
        });
    }
    if let Some(url) = &options.webhook {
        webhook::notify(url, &report.profiles).await?;
    }
    Ok(report)
}

/// Decides the sequence of the profile's manifest: the previous one when the
/// manifest is byte-identical, else the previous plus one (1 for a first
/// publication).
async fn plan_profile(
    store: &dyn ObjectStore,
    build: &ProfileBuild,
    assets: Option<AssetsRef>,
) -> Result<Plan, PublishError> {
    let id = build.id.clone();
    let test = build.test();
    let Some(previous) = read_previous(store, &id, test).await? else {
        return Ok(Plan {
            manifest: Some(build.manifest(1, assets).to_json()),
            sequence: 1,
            id,
            test,
            carry: None,
            stale: false,
        });
    };
    if build.manifest(previous.sequence, assets.clone()).to_json() == previous.manifest {
        return Ok(Plan {
            sequence: previous.sequence,
            manifest: None,
            carry: previous.at_other.then_some(previous.ref_bytes),
            stale: previous.stale,
            test,
            id,
        });
    }
    let sequence = previous
        .sequence
        .checked_add(1)
        .ok_or_else(|| PublishError::SequenceOverflow(id.clone()))?;
    Ok(Plan {
        manifest: Some(build.manifest(sequence, assets).to_json()),
        sequence,
        test,
        carry: None,
        stale: previous.stale,
        id,
    })
}

/// What the profile's current ref says.
struct Previous {
    sequence: u64,
    manifest: Vec<u8>,
    ref_bytes: Vec<u8>,
    /// The winning ref sits at the key the profile does not belong to now.
    at_other: bool,
    /// The other key holds a ref too: it must go once the target is written.
    stale: bool,
}

/// The ref the profile has, from either key; with both present the higher
/// sequence wins (the target key on a tie). `None` before the first
/// publication. A ref that exists but cannot be followed is an error:
/// guessing a sequence could roll players back.
async fn read_previous(
    store: &dyn ObjectStore,
    id: &ProfileId,
    test: bool,
) -> Result<Option<Previous>, PublishError> {
    let at_target = read_ref(store, id, &ref_key(id, test)).await?;
    let at_other = read_ref(store, id, &ref_key(id, !test)).await?;
    Ok(match (at_target, at_other) {
        (None, None) => None,
        (Some(found), None) => Some(found.into_previous(false, false)),
        (None, Some(found)) => Some(found.into_previous(true, true)),
        (Some(target), Some(other)) if other.sequence > target.sequence => {
            Some(other.into_previous(true, true))
        }
        (Some(target), Some(_)) => Some(target.into_previous(false, true)),
    })
}

struct FoundRef {
    sequence: u64,
    manifest: Vec<u8>,
    ref_bytes: Vec<u8>,
}

impl FoundRef {
    fn into_previous(self, at_other: bool, stale: bool) -> Previous {
        Previous {
            sequence: self.sequence,
            manifest: self.manifest,
            ref_bytes: self.ref_bytes,
            at_other,
            stale,
        }
    }
}

/// The ref stored at `ref_key` and the manifest it points to, or `None` when
/// there is no ref.
async fn read_ref(
    store: &dyn ObjectStore,
    id: &ProfileId,
    ref_key: &str,
) -> Result<Option<FoundRef>, PublishError> {
    #[derive(Deserialize)]
    struct Sequence {
        sequence: u64,
    }

    let unreadable = |reason: String| PublishError::PreviousRef {
        profile: id.clone(),
        reason,
    };

    let ref_bytes = match get_bytes(store, ref_key).await {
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
    let Sequence { sequence } = serde_json::from_slice(&manifest)
        .map_err(|e| unreadable(format!("manifest object: {e}")))?;
    Ok(Some(FoundRef {
        sequence,
        manifest,
        ref_bytes,
    }))
}

pub(crate) fn store_path(key: &str) -> StorePath {
    // Keys are built from hex digests and validated profile ids.
    StorePath::from(key)
}

async fn get_bytes(store: &dyn ObjectStore, key: &str) -> Result<Vec<u8>, PublishError> {
    let storage = |source| PublishError::Storage {
        key: key.to_owned(),
        source,
    };
    let result = store.get(&store_path(key)).await.map_err(storage)?;
    Ok(result.bytes().await.map_err(storage)?.to_vec())
}

async fn put_bytes(store: &dyn ObjectStore, key: &str, bytes: Vec<u8>) -> Result<(), PublishError> {
    store
        .put(&store_path(key), PutPayload::from(bytes))
        .await
        .map_err(|source| PublishError::Storage {
            key: key.to_owned(),
            source,
        })?;
    Ok(())
}

/// Deletes `key`; a key that is already gone is fine.
async fn delete_key(store: &dyn ObjectStore, key: &str) -> Result<(), PublishError> {
    match store.delete(&store_path(key)).await {
        Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
        Err(source) => Err(PublishError::Storage {
            key: key.to_owned(),
            source,
        }),
    }
}
