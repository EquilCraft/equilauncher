//! Opening the storage target: a local directory or an S3-compatible bucket.

use std::io;
use std::path::Path;
use std::sync::Arc;

use object_store::ObjectStore;
use object_store::aws::AmazonS3Builder;
use object_store::local::LocalFileSystem;
use object_store::prefix::PrefixStore;

const S3_SCHEME: &str = "s3://";

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("invalid storage target `{target}`: {reason}")]
    InvalidTarget { target: String, reason: String },
    #[error("cannot create storage directory {path}: {source}")]
    CreateDir {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("storage backend error: {0}")]
    Backend(#[from] object_store::Error),
}

/// `s3://bucket[/prefix]` opens the bucket (credentials and endpoint from the
/// `AWS_*` environment) under the prefix; anything else is a local directory,
/// created when missing.
pub fn open_store(target: &str) -> Result<Arc<dyn ObjectStore>, StorageError> {
    if target.starts_with(S3_SCHEME) {
        open_s3(target)
    } else {
        open_local(Path::new(target))
    }
}

fn open_s3(target: &str) -> Result<Arc<dyn ObjectStore>, StorageError> {
    let invalid = |reason: &str| StorageError::InvalidTarget {
        target: target.to_owned(),
        reason: reason.to_owned(),
    };
    let url = url::Url::parse(target).map_err(|e| invalid(&e.to_string()))?;
    let bucket = url
        .host_str()
        .filter(|b| !b.is_empty())
        .ok_or_else(|| invalid("the bucket name is missing"))?;
    let prefix = url.path().trim_matches('/');

    let s3 = AmazonS3Builder::from_env()
        .with_bucket_name(bucket)
        .build()?;
    if prefix.is_empty() {
        return Ok(Arc::new(s3));
    }
    let prefix = object_store::path::Path::parse(prefix).map_err(|e| invalid(&e.to_string()))?;
    Ok(Arc::new(PrefixStore::new(s3, prefix)))
}

fn open_local(dir: &Path) -> Result<Arc<dyn ObjectStore>, StorageError> {
    std::fs::create_dir_all(dir).map_err(|source| StorageError::CreateDir {
        path: dir.display().to_string(),
        source,
    })?;
    Ok(Arc::new(LocalFileSystem::new_with_prefix(dir)?))
}
