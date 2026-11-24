//! Mojang assets: the only thing the publisher fetches from outside. Players
//! never talk to Mojang; the objects are stored in project storage.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::time::Duration;

use equil_format::assets::{AssetList, AssetObject, MojangIndex};
use equil_format::hash::hash_bytes;
use equil_format::manifest::{AssetsRef, ObjectRef};
use futures::{StreamExt, TryStreamExt, stream};
use object_store::ObjectStore;
use serde::Deserialize;
use url::Url;

use super::PublishError;
use super::upload::{CONCURRENCY, Counts, Source, Upload, upload_one};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const ATTEMPTS: u32 = 3;
const BACKOFF: Duration = Duration::from_millis(500);

/// Where Mojang's metadata and asset objects come from. The defaults are the
/// real servers; tests point both at a local fake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MojangUrls {
    pub version_manifest: Url,
    /// The base of `<sha1[0..2]>/<sha1>` object URLs.
    pub resources: Url,
}

impl Default for MojangUrls {
    fn default() -> Self {
        // Both literals are valid URLs; a test pins this.
        #[allow(clippy::expect_used)]
        Self {
            version_manifest: Url::parse(
                "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
            )
            .expect("the default version manifest URL is valid"),
            resources: Url::parse("https://resources.download.minecraft.net/")
                .expect("the default resources URL is valid"),
        }
    }
}

/// The HTTP client for Mojang and the webhook.
pub(crate) fn http_client() -> Result<reqwest::Client, PublishError> {
    reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .build()
        .map_err(|e| PublishError::HttpClient(e.to_string()))
}

#[derive(Deserialize)]
struct VersionManifest {
    versions: Vec<VersionEntry>,
}

#[derive(Clone, Deserialize)]
struct VersionEntry {
    id: String,
    url: Url,
}

#[derive(Deserialize)]
struct VersionJson {
    #[serde(rename = "assetIndex")]
    asset_index: Option<IndexInfo>,
}

#[derive(Clone, Deserialize)]
struct IndexInfo {
    id: String,
    url: Url,
}

/// Publishes the assets of the asset index of every given Minecraft version
/// and returns the manifest reference of each version. Versions that name the
/// same index share one publication. Order of writes: objects, the index, the
/// asset list.
pub(crate) async fn publish_assets(
    store: &dyn ObjectStore,
    urls: &MojangUrls,
    versions: &BTreeSet<String>,
) -> Result<(HashMap<String, AssetsRef>, Counts), PublishError> {
    let mut mojang = Mojang {
        http: http_client()?,
        urls,
        store,
        versions: None,
    };
    let mut published: HashMap<String, AssetsRef> = HashMap::new();
    let mut refs = HashMap::new();
    let mut counts = Counts::default();
    for version in versions {
        let info = mojang.index_of(version).await?;
        let assets = match published.get(&info.id) {
            Some(assets) => assets.clone(),
            None => {
                let assets = mojang.publish_index(&info, &mut counts).await?;
                published.insert(info.id.clone(), assets.clone());
                assets
            }
        };
        refs.insert(version.clone(), assets);
    }
    Ok((refs, counts))
}

struct Mojang<'a> {
    http: reqwest::Client,
    urls: &'a MojangUrls,
    store: &'a dyn ObjectStore,
    /// The version manifest, fetched on first use.
    versions: Option<Vec<VersionEntry>>,
}

impl Mojang<'_> {
    async fn publish_index(
        &mut self,
        info: &IndexInfo,
        counts: &mut Counts,
    ) -> Result<AssetsRef, PublishError> {
        let index_id = info.id.as_str();
        tracing::info!(index = index_id, "publishing Mojang assets");
        let index_bytes = get(&self.http, &info.url).await?;
        let index = MojangIndex::from_json(&index_bytes).map_err(|e| PublishError::AssetIndex {
            index_id: index_id.to_owned(),
            reason: e.to_string(),
        })?;

        // Names that share a hash share an object.
        let mut distinct: BTreeMap<&str, u64> = BTreeMap::new();
        for object in index.objects.values() {
            distinct.entry(&object.hash).or_insert(object.size);
        }
        let distinct: Vec<(String, u64)> = distinct
            .into_iter()
            .map(|(sha1, size)| (sha1.to_owned(), size))
            .collect();

        let results: Vec<(AssetObject, bool)> = stream::iter(distinct)
            .map(|(sha1, size)| self.fetch_object(sha1, size))
            .buffer_unordered(CONCURRENCY)
            .try_collect()
            .await?;
        let mut objects = Vec::with_capacity(results.len());
        for (object, written) in results {
            counts.record(written);
            objects.push(object);
        }
        objects.sort_by(|a, b| a.sha1.cmp(&b.sha1));

        let index_ref = self.store_bytes(index_bytes, counts).await?;
        let list = AssetList::new(index_id.to_owned(), index_ref, objects).to_json();
        let list_ref = self.store_bytes(list, counts).await?;
        Ok(AssetsRef {
            index_id: index_id.to_owned(),
            list: list_ref,
        })
    }

    async fn store_bytes(
        &self,
        bytes: Vec<u8>,
        counts: &mut Counts,
    ) -> Result<ObjectRef, PublishError> {
        let object = ObjectRef {
            hash: hash_bytes(&bytes),
            size: bytes.len() as u64,
        };
        let upload = Upload {
            hash: object.hash,
            size: object.size,
            source: Source::Bytes(bytes),
        };
        counts.record(upload_one(self.store, upload).await?);
        Ok(object)
    }

    /// Downloads one object, checks its size and stores it under its BLAKE3.
    /// `true` when it was written, `false` when it was already there.
    async fn fetch_object(
        &self,
        sha1: String,
        size: u64,
    ) -> Result<(AssetObject, bool), PublishError> {
        if sha1.len() != 40 || !sha1.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(PublishError::BadAssetHash(sha1));
        }
        let url = self.urls.object_url(&sha1)?;
        let bytes = get(&self.http, &url).await?;
        if bytes.len() as u64 != size {
            return Err(PublishError::AssetSize {
                sha1,
                expected: size,
                actual: bytes.len() as u64,
            });
        }
        // Only SHA-1 would prove the bytes are Mojang's, and no SHA-1 crate is
        // allowed; the size and the HTTPS transport are the check.
        let (bytes, hash) = tokio::task::spawn_blocking(move || {
            let hash = hash_bytes(&bytes);
            (bytes, hash)
        })
        .await?;
        let upload = Upload {
            hash,
            size,
            source: Source::Bytes(bytes),
        };
        let written = upload_one(self.store, upload).await?;
        Ok((AssetObject { sha1, hash, size }, written))
    }

    /// The asset index named by the version JSON of `version`, which is the
    /// entry with exactly that id in Mojang's version manifest.
    async fn index_of(&mut self, version: &str) -> Result<IndexInfo, PublishError> {
        let entry = self
            .version_entry(version)
            .await?
            .ok_or_else(|| PublishError::MinecraftVersionNotFound(version.to_owned()))?;
        let bytes = get(&self.http, &entry.url).await?;
        let json: VersionJson =
            serde_json::from_slice(&bytes).map_err(|e| PublishError::MojangJson {
                url: entry.url.to_string(),
                reason: e.to_string(),
            })?;
        json.asset_index
            .ok_or_else(|| PublishError::NoAssetIndex(version.to_owned()))
    }

    async fn version_entry(&mut self, id: &str) -> Result<Option<VersionEntry>, PublishError> {
        if self.versions.is_none() {
            let url = &self.urls.version_manifest;
            let bytes = get(&self.http, url).await?;
            let manifest: VersionManifest =
                serde_json::from_slice(&bytes).map_err(|e| PublishError::MojangJson {
                    url: url.to_string(),
                    reason: e.to_string(),
                })?;
            self.versions = Some(manifest.versions);
        }
        Ok(self
            .versions
            .iter()
            .flatten()
            .find(|entry| entry.id == id)
            .cloned())
    }
}

impl MojangUrls {
    fn object_url(&self, sha1: &str) -> Result<Url, PublishError> {
        let mut base = self.resources.clone();
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        let relative = format!("{}/{sha1}", &sha1[..2]);
        base.join(&relative).map_err(|e| PublishError::MojangJson {
            url: self.resources.to_string(),
            reason: e.to_string(),
        })
    }
}

/// One failed attempt of a GET.
struct Failed {
    reason: String,
    /// A network error or a server-side status may pass on a retry.
    retryable: bool,
}

/// GET with 3 attempts and a growing pause between them. Client errors such
/// as 404 are final.
async fn get(http: &reqwest::Client, url: &Url) -> Result<Vec<u8>, PublishError> {
    let mut attempt = 1;
    loop {
        match try_get(http, url).await {
            Ok(bytes) => return Ok(bytes),
            Err(failed) if failed.retryable && attempt < ATTEMPTS => {
                tracing::warn!(%url, attempt, "{}; retrying", failed.reason);
                tokio::time::sleep(BACKOFF * attempt).await;
                attempt += 1;
            }
            Err(failed) => {
                return Err(PublishError::Download {
                    url: url.to_string(),
                    reason: failed.reason,
                });
            }
        }
    }
}

async fn try_get(http: &reqwest::Client, url: &Url) -> Result<Vec<u8>, Failed> {
    let network = |e: reqwest::Error| Failed {
        reason: e.without_url().to_string(),
        retryable: true,
    };
    let response = http.get(url.clone()).send().await.map_err(network)?;
    let status = response.status();
    if !status.is_success() {
        return Err(Failed {
            reason: format!("HTTP {status}"),
            retryable: status.is_server_error() || status.as_u16() == 429,
        });
    }
    Ok(response.bytes().await.map_err(network)?.to_vec())
}
