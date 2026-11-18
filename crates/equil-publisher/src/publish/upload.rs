//! Uploading content-addressed objects: only the missing ones, several at once.

use std::path::PathBuf;

use equil_format::hash::{Blake3Hash, Hasher, hash_bytes};
use equil_format::storage::object_key;
use futures::{StreamExt, TryStreamExt, stream};
use object_store::{ObjectStore, ObjectStoreExt, PutPayload, WriteMultipart};
use tokio::io::AsyncReadExt;

use super::{PublishError, store_path};

/// Objects in flight at once.
pub(crate) const CONCURRENCY: usize = 16;
/// Files up to this size are sent in one request, larger ones as a multipart
/// upload so they are never held in memory whole.
const SINGLE_PUT_LIMIT: u64 = 8 * 1024 * 1024;
const PART_SIZE: usize = 8 * 1024 * 1024;
const PARTS_IN_FLIGHT: usize = 4;

pub(crate) enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// An object to store under the key derived from `hash`.
pub(crate) struct Upload {
    pub hash: Blake3Hash,
    pub size: u64,
    pub source: Source,
}

#[derive(Debug, Default)]
pub(crate) struct Counts {
    pub uploaded: usize,
    pub skipped: usize,
}

impl Counts {
    /// `written` as returned by `upload_one`.
    pub fn record(&mut self, written: bool) {
        if written {
            self.uploaded += 1;
        } else {
            self.skipped += 1;
        }
    }
}

/// Stores every object that is not there yet. Equal hashes are sent once.
pub(crate) async fn upload_objects(
    store: &dyn ObjectStore,
    mut uploads: Vec<Upload>,
) -> Result<Counts, PublishError> {
    uploads.sort_by_key(|u| u.hash);
    uploads.dedup_by_key(|u| u.hash);

    stream::iter(uploads)
        .map(|upload| upload_one(store, upload))
        .buffer_unordered(CONCURRENCY)
        .try_fold(Counts::default(), |mut counts, written| async move {
            counts.record(written);
            Ok(counts)
        })
        .await
}

/// `true` when the object was written, `false` when it was already there.
pub(crate) async fn upload_one(
    store: &dyn ObjectStore,
    upload: Upload,
) -> Result<bool, PublishError> {
    let key = object_key(&upload.hash);
    let location = store_path(&key);
    let storage = |source| PublishError::Storage {
        key: key.clone(),
        source,
    };

    match store.head(&location).await {
        Ok(_) => return Ok(false),
        Err(object_store::Error::NotFound { .. }) => {}
        Err(e) => return Err(storage(e)),
    }

    match upload.source {
        Source::Bytes(bytes) => {
            store
                .put(&location, PutPayload::from(bytes))
                .await
                .map_err(storage)?;
        }
        Source::File(path) if upload.size <= SINGLE_PUT_LIMIT => {
            let bytes = tokio::fs::read(&path)
                .await
                .map_err(|source| PublishError::Io {
                    path: path.clone(),
                    source,
                })?;
            // The file was hashed earlier; refuse to store different bytes
            // under that hash.
            if bytes.len() as u64 != upload.size || hash_bytes(&bytes) != upload.hash {
                return Err(PublishError::ChangedWhileUploading(path));
            }
            store
                .put(&location, PutPayload::from(bytes))
                .await
                .map_err(storage)?;
        }
        Source::File(path) => {
            upload_streamed(store, &location, &path, &upload.hash, upload.size)
                .await
                .map_err(|e| match e {
                    StreamError::Publish(e) => e,
                    StreamError::Store(source) => storage(source),
                })?;
        }
    }
    Ok(true)
}

enum StreamError {
    Publish(PublishError),
    Store(object_store::Error),
}

/// Multipart upload that re-hashes the bytes it sends and aborts when they
/// differ from what was hashed during the scan.
async fn upload_streamed(
    store: &dyn ObjectStore,
    location: &object_store::path::Path,
    path: &PathBuf,
    hash: &Blake3Hash,
    size: u64,
) -> Result<(), StreamError> {
    let io = |source| {
        StreamError::Publish(PublishError::Io {
            path: path.clone(),
            source,
        })
    };
    let mut file = tokio::fs::File::open(path).await.map_err(io)?;
    let upload = store
        .put_multipart(location)
        .await
        .map_err(StreamError::Store)?;
    let mut writer = WriteMultipart::new_with_chunk_size(upload, PART_SIZE);
    let mut hasher = Hasher::new();
    let mut buf = vec![0u8; 1024 * 1024];

    let read_result: Result<(), StreamError> = async {
        loop {
            let n = file.read(&mut buf).await.map_err(io)?;
            if n == 0 {
                return Ok(());
            }
            hasher.update(&buf[..n]);
            writer
                .wait_for_capacity(PARTS_IN_FLIGHT)
                .await
                .map_err(StreamError::Store)?;
            writer.write(&buf[..n]);
        }
    }
    .await;

    let (actual_hash, actual_size) = hasher.finalize();
    let verdict = read_result.and_then(|()| {
        if actual_hash == *hash && actual_size == size {
            Ok(())
        } else {
            Err(StreamError::Publish(PublishError::ChangedWhileUploading(
                path.clone(),
            )))
        }
    });
    match verdict {
        Ok(()) => {
            writer.finish().await.map_err(StreamError::Store)?;
            Ok(())
        }
        Err(e) => {
            // The original error is the one worth reporting.
            if let Err(abort) = writer.abort().await {
                tracing::warn!("cannot abort the upload of {}: {abort}", path.display());
            }
            Err(e)
        }
    }
}
