//! The prestarter's own small HTTP fetcher.
//!
//! Storage rules (`docs/en/spec/storage.md`, "Several storage bases"): up to
//! four attempts with pauses of 0.5, 1 and 2 seconds; objects rotate through
//! the bases, a ref keeps its exact URL; no `Range`, no compression.

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use equil_format::hash::{Blake3Hash, Hasher, hash_bytes};
use equil_format::storage::object_key;
use reqwest::{Response, Url};
use tokio::io::AsyncWriteExt;

use crate::model::Progress;

/// A release ref is a few hundred bytes; this is a generous ceiling.
pub const MAX_REF_SIZE: u64 = 64 * 1024;
const ATTEMPTS: usize = 4;
const DEFAULT_BACKOFF: Duration = Duration::from_millis(500);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// A stalled transfer fails after this long without a byte.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const SPEED_WINDOW: Duration = Duration::from_secs(1);

#[derive(Debug, thiserror::Error)]
pub enum FetchError {
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("the storage answered with HTTP status {0}")]
    Status(u16),
    #[error("the file is larger than the allowed {limit} bytes")]
    TooLarge { limit: u64 },
    #[error("size mismatch: expected {expected} bytes, got {actual}")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("the file is longer than the expected {expected} bytes")]
    TooLong { expected: u64 },
    #[error("BLAKE3 hash mismatch")]
    HashMismatch,
    #[error("the backend gave no storage base")]
    NoStorage,
    #[error("the HTTP client could not start: {0}")]
    Client(String),
    #[error("invalid URL: {0}")]
    Url(String),
    #[error("disk error: {0}")]
    Io(#[from] io::Error),
}

impl FetchError {
    /// True when the bytes arrived but do not match what was signed.
    pub fn is_damage(&self) -> bool {
        matches!(
            self,
            Self::TooLarge { .. }
                | Self::SizeMismatch { .. }
                | Self::TooLong { .. }
                | Self::HashMismatch
        )
    }
}

#[derive(Debug, Clone)]
pub struct Fetcher {
    /// The builder fails only when the TLS backend cannot start; the error is
    /// kept and reported by the first request.
    http: Result<reqwest::Client, String>,
    storages: Vec<Url>,
    backoff: Duration,
}

impl Fetcher {
    /// `storages` are the bases from `GET /meta`, in order.
    pub fn new(storages: Vec<Url>) -> Self {
        let storages = storages
            .into_iter()
            .map(|mut base| {
                if !base.path().ends_with('/') {
                    let path = format!("{}/", base.path());
                    base.set_path(&path);
                }
                base
            })
            .collect();
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .user_agent(concat!("equil-prestarter/", env!("CARGO_PKG_VERSION")))
            .no_gzip()
            .no_zstd()
            .build()
            .map_err(|e| e.to_string());
        Self {
            http,
            storages,
            backoff: DEFAULT_BACKOFF,
        }
    }

    /// The first pause; it doubles after each failed attempt.
    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    /// A ref, from exactly `url`, at most [`MAX_REF_SIZE`] bytes.
    pub async fn fetch_ref(&self, url: &Url) -> Result<Vec<u8>, FetchError> {
        let mut last = FetchError::NoStorage;
        for attempt in 0..ATTEMPTS {
            match self.get_limited(url, MAX_REF_SIZE).await {
                Ok(bytes) => return Ok(bytes),
                Err(e) => last = e,
            }
            self.pause(attempt).await;
        }
        Err(last)
    }

    /// An immutable object of `size` bytes, checked against `hash`.
    pub async fn fetch_object(&self, hash: &Blake3Hash, size: u64) -> Result<Vec<u8>, FetchError> {
        let mut last = FetchError::NoStorage;
        for attempt in 0..ATTEMPTS {
            let result = match self.object_url(hash, attempt) {
                Ok(url) => self.object_once(&url, hash, size).await,
                Err(e) => Err(e),
            };
            match result {
                Ok(bytes) => return Ok(bytes),
                Err(e) => last = e,
            }
            self.pause(attempt).await;
        }
        Err(last)
    }

    /// Writes the object to `dest`: never more than `size` bytes, hashed on
    /// the way. A failed attempt leaves no `dest`.
    pub async fn download(
        &self,
        hash: &Blake3Hash,
        size: u64,
        dest: &Path,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), FetchError> {
        let mut last = FetchError::NoStorage;
        for attempt in 0..ATTEMPTS {
            let result = match self.object_url(hash, attempt) {
                Ok(url) => self.download_once(&url, hash, size, dest, progress).await,
                Err(e) => Err(e),
            };
            match result {
                Ok(()) => return Ok(()),
                Err(e) => {
                    remove_quietly(dest).await;
                    last = e;
                }
            }
            self.pause(attempt).await;
        }
        Err(last)
    }

    /// The pause after a failed attempt; none after the last one.
    async fn pause(&self, attempt: usize) {
        if attempt + 1 < ATTEMPTS {
            tokio::time::sleep(self.backoff * (1 << attempt)).await;
        }
    }

    /// Attempt `n` uses base `n`, wrapping around.
    fn object_url(&self, hash: &Blake3Hash, attempt: usize) -> Result<Url, FetchError> {
        if self.storages.is_empty() {
            return Err(FetchError::NoStorage);
        }
        let base = &self.storages[attempt % self.storages.len()];
        base.join(&object_key(hash))
            .map_err(|e| FetchError::Url(e.to_string()))
    }

    async fn get(&self, url: &Url) -> Result<Response, FetchError> {
        let http = self
            .http
            .as_ref()
            .map_err(|e| FetchError::Client(e.clone()))?;
        let response = http.get(url.clone()).send().await?;
        let status = response.status();
        if !status.is_success() {
            return Err(FetchError::Status(status.as_u16()));
        }
        Ok(response)
    }

    async fn get_limited(&self, url: &Url, limit: u64) -> Result<Vec<u8>, FetchError> {
        let mut response = self.get(url).await?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if body.len() as u64 + chunk.len() as u64 > limit {
                return Err(FetchError::TooLarge { limit });
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    async fn object_once(
        &self,
        url: &Url,
        hash: &Blake3Hash,
        size: u64,
    ) -> Result<Vec<u8>, FetchError> {
        let mut response = self.get(url).await?;
        let mut body = Vec::with_capacity(size.min(1 << 20) as usize);
        while let Some(chunk) = response.chunk().await? {
            if body.len() as u64 + chunk.len() as u64 > size {
                return Err(FetchError::TooLong { expected: size });
            }
            body.extend_from_slice(&chunk);
        }
        if body.len() as u64 != size {
            return Err(FetchError::SizeMismatch {
                expected: size,
                actual: body.len() as u64,
            });
        }
        if hash_bytes(&body) != *hash {
            return Err(FetchError::HashMismatch);
        }
        Ok(body)
    }

    async fn download_once(
        &self,
        url: &Url,
        hash: &Blake3Hash,
        size: u64,
        dest: &Path,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<(), FetchError> {
        let mut response = self.get(url).await?;
        let mut file = tokio::fs::File::create(dest).await?;
        let mut hasher = Hasher::new();
        let mut meter = SpeedMeter::new();
        let mut done = 0u64;
        progress(Progress {
            done,
            total: size,
            bytes_per_sec: 0,
        });
        while let Some(chunk) = response.chunk().await? {
            let room = size - done;
            // Never write past the signed size.
            let take = room.min(chunk.len() as u64) as usize;
            let kept = &chunk[..take];
            file.write_all(kept).await?;
            hasher.update(kept);
            done += take as u64;
            if take < chunk.len() {
                return Err(FetchError::TooLong { expected: size });
            }
            progress(Progress {
                done,
                total: size,
                bytes_per_sec: meter.add(take as u64),
            });
        }
        if done != size {
            return Err(FetchError::SizeMismatch {
                expected: size,
                actual: done,
            });
        }
        file.flush().await?;
        file.sync_all().await?;
        let (actual, _) = hasher.finalize();
        if actual != *hash {
            return Err(FetchError::HashMismatch);
        }
        Ok(())
    }
}

async fn remove_quietly(path: &Path) {
    if let Err(e) = tokio::fs::remove_file(path).await
        && e.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!("could not remove {}: {e}", path.display());
    }
}

/// Bytes per second over windows of about one second. Before the first window
/// closes it reports the average since the start.
struct SpeedMeter {
    start: Instant,
    window_start: Instant,
    window_bytes: u64,
    total_bytes: u64,
    last: u64,
}

impl SpeedMeter {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            start: now,
            window_start: now,
            window_bytes: 0,
            total_bytes: 0,
            last: 0,
        }
    }

    fn add(&mut self, bytes: u64) -> u64 {
        self.window_bytes += bytes;
        self.total_bytes += bytes;
        let now = Instant::now();
        let window = now.duration_since(self.window_start);
        if window >= SPEED_WINDOW {
            self.last = per_sec(self.window_bytes, window);
            self.window_start = now;
            self.window_bytes = 0;
        } else if self.last == 0 {
            self.last = per_sec(self.total_bytes, now.duration_since(self.start));
        }
        self.last
    }
}

fn per_sec(bytes: u64, over: Duration) -> u64 {
    let secs = over.as_secs_f64();
    if secs <= 0.0 {
        return 0;
    }
    (bytes as f64 / secs) as u64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{self as ts, TestServer};
    use equil_format::hash::hash_bytes;

    const FAST: Duration = Duration::from_millis(5);

    fn fetcher(servers: &[&TestServer]) -> Fetcher {
        Fetcher::new(servers.iter().map(|s| s.url()).collect()).with_backoff(FAST)
    }

    fn path_of(bytes: &[u8]) -> String {
        format!("/{}", object_key(&hash_bytes(bytes)))
    }

    #[tokio::test]
    async fn fetch_ref_returns_the_bytes() {
        let server = TestServer::start().await;
        server.put("launcher/current.json", b"{\"x\":1}".to_vec());
        let url = server.url().join("launcher/current.json").unwrap();
        let bytes = fetcher(&[&server]).fetch_ref(&url).await.unwrap();
        assert_eq!(bytes, b"{\"x\":1}");
    }

    #[tokio::test]
    async fn fetch_ref_limits_size() {
        let server = TestServer::start().await;
        server.put("big", vec![0; MAX_REF_SIZE as usize + 1]);
        server.put("fits", vec![0; MAX_REF_SIZE as usize]);
        let f = fetcher(&[&server]);
        let err = f.fetch_ref(&server.url().join("big").unwrap()).await;
        assert!(matches!(err, Err(FetchError::TooLarge { .. })), "{err:?}");
        assert!(err.unwrap_err().is_damage());
        let ok = f.fetch_ref(&server.url().join("fits").unwrap()).await;
        assert_eq!(ok.unwrap().len(), MAX_REF_SIZE as usize);
    }

    #[tokio::test]
    async fn fetch_ref_makes_four_attempts_at_the_same_url() {
        let server = TestServer::start().await;
        let other = TestServer::start().await;
        server.fail("/ref");
        let url = server.url().join("ref").unwrap();
        let err = fetcher(&[&server, &other]).fetch_ref(&url).await;
        assert!(matches!(err, Err(FetchError::Status(500))), "{err:?}");
        assert_eq!(server.requests_for("/ref"), 4);
        assert!(other.requests().is_empty());
    }

    #[tokio::test]
    async fn pauses_double_between_attempts() {
        let server = TestServer::start().await;
        server.fail("/ref");
        let url = server.url().join("ref").unwrap();
        let f = Fetcher::new(vec![server.url()]).with_backoff(Duration::from_millis(40));
        let started = Instant::now();
        assert!(f.fetch_ref(&url).await.is_err());
        // 40 + 80 + 160 ms, and no pause after the last attempt.
        assert!(started.elapsed() >= Duration::from_millis(280));
    }

    #[tokio::test]
    async fn fetch_object_checks_size_and_hash() {
        let server = TestServer::start().await;
        let bytes = b"object bytes".to_vec();
        let hash = ts::put_object(&server, &bytes);
        let f = fetcher(&[&server]);
        assert_eq!(f.fetch_object(&hash, 12).await.unwrap(), bytes);
        let err = f.fetch_object(&hash, 13).await.unwrap_err();
        assert!(matches!(err, FetchError::SizeMismatch { .. }), "{err:?}");
        let err = f.fetch_object(&hash, 5).await.unwrap_err();
        assert!(matches!(err, FetchError::TooLong { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn fetch_object_rotates_bases() {
        let first = TestServer::start().await;
        let second = TestServer::start().await;
        let bytes = b"mirrored".to_vec();
        let hash = ts::put_object(&second, &bytes);
        let got = fetcher(&[&first, &second])
            .fetch_object(&hash, bytes.len() as u64)
            .await
            .unwrap();
        assert_eq!(got, bytes);
        let path = path_of(&bytes);
        assert_eq!(first.requests_for(&path), 1);
        assert_eq!(second.requests_for(&path), 1);
    }

    #[tokio::test]
    async fn rotation_wraps_back_to_the_first_base() {
        let first = TestServer::start().await;
        let second = TestServer::start().await;
        let bytes = b"only on neither".to_vec();
        let hash = hash_bytes(&bytes);
        let err = fetcher(&[&first, &second])
            .fetch_object(&hash, bytes.len() as u64)
            .await;
        assert!(matches!(err, Err(FetchError::Status(404))), "{err:?}");
        let path = path_of(&bytes);
        assert_eq!(first.requests_for(&path), 2);
        assert_eq!(second.requests_for(&path), 2);
    }

    #[tokio::test]
    async fn a_bad_body_on_the_first_base_falls_over_to_the_second() {
        let first = TestServer::start().await;
        let second = TestServer::start().await;
        let bytes = b"the right bytes".to_vec();
        let hash = ts::put_object(&second, &bytes);
        first.put(&object_key(&hash), b"the wrong bytes".to_vec());
        let got = fetcher(&[&first, &second])
            .fetch_object(&hash, bytes.len() as u64)
            .await
            .unwrap();
        assert_eq!(got, bytes);
    }

    #[tokio::test]
    async fn requests_carry_no_range_and_no_compression() {
        let server = TestServer::start().await;
        let hash = ts::put_object(&server, b"plain");
        fetcher(&[&server]).fetch_object(&hash, 5).await.unwrap();
        let requests = server.requests();
        assert!(!requests.is_empty());
        for r in requests {
            assert!(!r.has_header("range"), "{r:?}");
            assert!(!r.has_header("accept-encoding"), "{r:?}");
        }
    }

    #[tokio::test]
    async fn download_writes_the_file_and_reports_progress() {
        let server = TestServer::start().await;
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let hash = ts::put_object(&server, &bytes);
        server.slow(&path_of(&bytes), Duration::from_millis(1100));
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("launcher.part");
        let mut seen = Vec::new();
        fetcher(&[&server])
            .download(&hash, bytes.len() as u64, &dest, &mut |p| seen.push(p))
            .await
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), bytes);
        let last = seen.last().copied().unwrap();
        assert_eq!(last.done, bytes.len() as u64);
        assert_eq!(last.total, bytes.len() as u64);
        assert!(last.bytes_per_sec > 0);
        assert!(seen.windows(2).all(|w| w[0].done <= w[1].done));
        assert_eq!(seen[0].done, 0);
    }

    #[tokio::test]
    async fn a_hash_mismatch_is_damage_and_leaves_no_dest() {
        let server = TestServer::start().await;
        let wanted = hash_bytes(b"what was signed");
        // Same size, other bytes.
        server.put(&object_key(&wanted), b"what was forged".to_vec());
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("launcher.part");
        let err = fetcher(&[&server])
            .download(&wanted, 15, &dest, &mut |_| {})
            .await
            .unwrap_err();
        assert!(matches!(err, FetchError::HashMismatch), "{err:?}");
        assert!(err.is_damage());
        assert!(!dest.exists());
        assert_eq!(server.requests().len(), ATTEMPTS);
    }

    #[tokio::test]
    async fn download_never_writes_past_the_size() {
        let server = TestServer::start().await;
        let bytes = b"0123456789".to_vec();
        let hash = hash_bytes(&bytes[..4]);
        server.put(&object_key(&hash), bytes);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.part");
        let err = fetcher(&[&server])
            .download(&hash, 4, &dest, &mut |_| {})
            .await
            .unwrap_err();
        assert!(
            matches!(err, FetchError::TooLong { expected: 4 }),
            "{err:?}"
        );
        assert!(!dest.exists());
    }

    #[tokio::test]
    async fn a_short_body_leaves_no_dest() {
        let server = TestServer::start().await;
        let hash = hash_bytes(b"0123456789");
        server.put(&object_key(&hash), b"0123".to_vec());
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.part");
        let err = fetcher(&[&server])
            .download(&hash, 10, &dest, &mut |_| {})
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                FetchError::SizeMismatch {
                    expected: 10,
                    actual: 4
                }
            ),
            "{err:?}"
        );
        assert!(!dest.exists());
    }

    #[tokio::test]
    async fn no_storage_is_an_error() {
        let hash = hash_bytes(b"x");
        let f = Fetcher::new(Vec::new()).with_backoff(FAST);
        assert!(matches!(
            f.fetch_object(&hash, 1).await,
            Err(FetchError::NoStorage)
        ));
    }

    #[tokio::test]
    async fn a_base_without_a_trailing_slash_still_works() {
        let server = TestServer::start().await;
        let hash = ts::put_object(&server, b"abc");
        let base = Url::parse(server.url().as_str().trim_end_matches('/')).unwrap();
        let f = Fetcher::new(vec![base]).with_backoff(FAST);
        assert_eq!(f.fetch_object(&hash, 3).await.unwrap(), b"abc");
    }
}
