//! Parallel object downloads from the project's storage.
//!
//! Every body is hashed while it streams into `<dest>.part`; a finished file is
//! never read again. A leftover `.part` is hashed once and resumed with a
//! `Range` request. Each item gets up to [`MAX_ATTEMPTS`] attempts, rotating
//! through the storage URLs with an exponential backoff.
//!
//! A [`CancelToken`] stops everything cooperatively: no item starts after it,
//! a body in flight stops at its next chunk and keeps its `.part` for the next
//! run, and no future that writes a file is ever dropped.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use equil_format::hash::{Blake3Hash, Hasher};
use equil_format::manifest::ObjectRef;
use equil_format::signed_ref::{VerifyError, verify_object};
use equil_format::storage::object_key;
use futures::future::join_all;
use reqwest::header::{CONTENT_RANGE, ETAG, IF_NONE_MATCH, RANGE};
use reqwest::{Response, StatusCode};
use tokio::fs;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::watch;
use url::Url;

use crate::cancel::CancelToken;
use crate::instance::PlayPhase;

/// Attempts per item, the first one included.
const MAX_ATTEMPTS: usize = 4;
const DEFAULT_BACKOFF: Duration = Duration::from_millis(500);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const SPEED_WINDOW: Duration = Duration::from_secs(1);
const READ_BUF: usize = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("no storage URL is given")]
    NoStorage,
    #[error("storage URL {0} cannot be a base")]
    BadStorage(Url),
    #[error("cannot build the HTTP client: {0}")]
    Client(#[source] reqwest::Error),
    #[error("downloading object {hash} failed: {reason}")]
    Failed { hash: Blake3Hash, reason: String },
    /// `url` has no query or fragment: a signed URL's query is a secret.
    #[error("fetching {url} failed: {reason}")]
    FetchFailed { url: String, reason: String },
    /// The [`CancelToken`] was cancelled.
    #[error("cancelled")]
    Cancelled,
}

/// Why one attempt failed; it is only ever shown inside [`DownloadError`].
#[derive(Debug, thiserror::Error)]
enum AttemptError {
    #[error("request failed: {0}")]
    Http(reqwest::Error),
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("unexpected HTTP status {0}")]
    Status(StatusCode),
    #[error("bad Content-Range in a partial response")]
    ContentRange,
    #[error("received {actual} bytes, expected {expected}")]
    Size { expected: u64, actual: u64 },
    #[error("the content does not match its hash")]
    Hash,
    #[error("the response is longer than {0} bytes")]
    TooLong(u64),
    #[error(transparent)]
    Verify(#[from] VerifyError),
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
    #[error("cancelled")]
    Cancelled,
}

/// `url` without its query and fragment.
fn redacted(url: &Url) -> String {
    let mut bare = url.clone();
    bare.set_query(None);
    bare.set_fragment(None);
    bare.to_string()
}

impl From<reqwest::Error> for AttemptError {
    /// The error's own text names the URL, which may carry a secret query;
    /// the callers name the URL themselves.
    fn from(error: reqwest::Error) -> Self {
        Self::Http(error.without_url())
    }
}

impl AttemptError {
    /// `Cancelled` stays a cancel; any other error becomes `failed(reason)`.
    fn into_download(self, failed: impl FnOnce(String) -> DownloadError) -> DownloadError {
        match self {
            Self::Cancelled => DownloadError::Cancelled,
            other => failed(other.to_string()),
        }
    }
}

/// When the work must stop: the caller's token, or a failure of a sibling
/// worker.
#[derive(Debug, Clone, Default)]
struct Stop {
    user: CancelToken,
    failed: CancelToken,
}

impl Stop {
    fn new(user: &CancelToken) -> Self {
        Self {
            user: user.clone(),
            failed: CancelToken::new(),
        }
    }

    fn is_set(&self) -> bool {
        self.user.is_cancelled() || self.failed.is_cancelled()
    }

    async fn wait(&self) {
        tokio::select! {
            () = self.user.cancelled() => {}
            () = self.failed.cancelled() => {}
        }
    }

    /// Awaits a network future, giving up when the work must stop. Only for
    /// futures that own no file work.
    async fn race<T>(&self, fut: impl Future<Output = T>) -> Result<T, AttemptError> {
        tokio::select! {
            biased;
            () = self.wait() => Err(AttemptError::Cancelled),
            value = fut => Ok(value),
        }
    }
}

/// The body of a successful response, at most `max_len` bytes long.
async fn read_success(
    mut resp: Response,
    max_len: u64,
    stop: &Stop,
) -> Result<Vec<u8>, AttemptError> {
    if !resp.status().is_success() {
        return Err(AttemptError::Status(resp.status()));
    }
    if resp.content_length().is_some_and(|len| len > max_len) {
        return Err(AttemptError::TooLong(max_len));
    }
    let mut body = Vec::new();
    while let Some(chunk) = stop.race(resp.chunk()).await?? {
        if (body.len() + chunk.len()) as u64 > max_len {
            return Err(AttemptError::TooLong(max_len));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn io_at(path: &Path) -> impl FnOnce(io::Error) -> AttemptError {
    let path = path.to_owned();
    move |source| AttemptError::Io { path, source }
}

/// One object to download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadItem {
    pub hash: Blake3Hash,
    pub size: u64,
    pub dest: PathBuf,
    /// Set the unix mode 0o755 (no effect on Windows).
    pub executable: bool,
}

/// Overall progress of one `download_all` call.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub total_bytes: u64,
    pub done_bytes: u64,
    /// Speed over about the last second.
    pub bytes_per_sec: u64,
}

/// The answer to a conditional fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conditional {
    /// The server still has the version the caller's ETag names.
    NotModified,
    Fetched {
        bytes: Vec<u8>,
        /// The `ETag` of the body, when the server sent one.
        etag: Option<String>,
    },
}

/// A downloader of one project's storage. Cloning is cheap and shares the
/// connections.
#[derive(Debug, Clone)]
pub struct Downloader {
    http: reqwest::Client,
    storages: Vec<Url>,
    parallel: usize,
    backoff: Duration,
    cancel: CancelToken,
    phase: Option<watch::Sender<PlayPhase>>,
}

impl Downloader {
    /// `storages` are the `storage` URLs of `/meta`, at least one; `parallel`
    /// is raised to 1 when it is 0.
    pub fn new(mut storages: Vec<Url>, parallel: usize) -> Result<Self, DownloadError> {
        if storages.is_empty() {
            return Err(DownloadError::NoStorage);
        }
        for url in &mut storages {
            if url.cannot_be_a_base() {
                return Err(DownloadError::BadStorage(url.clone()));
            }
            if !url.path().ends_with('/') {
                let path = format!("{}/", url.path());
                url.set_path(&path);
            }
        }
        // Compressed responses would make `Range` offsets meaningless.
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .no_gzip()
            .no_zstd()
            .user_agent(concat!("equilauncher/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(DownloadError::Client)?;
        Ok(Self {
            http,
            storages,
            parallel: parallel.max(1),
            backoff: DEFAULT_BACKOFF,
            cancel: CancelToken::default(),
            phase: None,
        })
    }

    /// Sets the base of the retry delay, `base × 2^n` after attempt `n`.
    #[must_use]
    pub fn with_backoff(mut self, base: Duration) -> Self {
        self.backoff = base;
        self
    }

    /// Stops every download of this downloader once `cancel` is cancelled.
    #[must_use]
    pub fn with_cancel(mut self, cancel: CancelToken) -> Self {
        self.cancel = cancel;
        self
    }

    /// The token of [`Downloader::with_cancel`]; the sync code checks it
    /// between files.
    pub fn cancel_token(&self) -> &CancelToken {
        &self.cancel
    }

    /// Makes [`Downloader::download_all`] report [`PlayPhase::Downloading`]
    /// while it has items, and [`PlayPhase::Checking`] when it is done.
    #[must_use]
    pub fn with_phase(mut self, phase: watch::Sender<PlayPhase>) -> Self {
        self.phase = Some(phase);
        self
    }

    fn report_phase(&self, phase: PlayPhase) {
        if let Some(tx) = &self.phase {
            tx.send_replace(phase);
        }
    }

    /// Downloads every item with up to `parallel` concurrent workers. The first
    /// item that fails all its attempts stops the rest: they end at their next
    /// chunk and keep their `.part` files. After a cancel no item starts and
    /// the result is [`DownloadError::Cancelled`].
    pub async fn download_all(
        &self,
        items: Vec<DownloadItem>,
        progress: &watch::Sender<Progress>,
    ) -> Result<(), DownloadError> {
        let total = items.iter().map(|i| i.size).sum();
        let reporter = Reporter::new(progress, total);
        let workers = self.parallel.min(items.len());
        if !items.is_empty() {
            self.report_phase(PlayPhase::Downloading);
        }
        let queue = Mutex::new(VecDeque::from(items));
        let stop = Stop::new(&self.cancel);
        let (reporter_ref, queue_ref, stop_ref) = (&reporter, &queue, &stop);
        // Every worker is awaited to its end: a worker that is dropped could
        // leave a write half done.
        let results = join_all((0..workers).map(|_| async move {
            loop {
                if stop_ref.is_set() {
                    return Err(DownloadError::Cancelled);
                }
                let next = queue_ref
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front();
                let Some(item) = next else {
                    return Ok(());
                };
                if let Err(e) = self.download_item(&item, reporter_ref, stop_ref).await {
                    stop_ref.failed.cancel();
                    return Err(e);
                }
            }
        }))
        .await;
        reporter.publish(true);
        self.report_phase(PlayPhase::Checking);
        let mut cancelled = false;
        for result in results {
            match result {
                Ok(()) => {}
                Err(DownloadError::Cancelled) => cancelled = true,
                // A cancel of the caller wins over an error that raced it.
                Err(e) if !self.cancel.is_cancelled() => return Err(e),
                Err(_) => cancelled = true,
            }
        }
        if cancelled {
            Err(DownloadError::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Downloads one object into memory, verified against its size and hash,
    /// with the same retries as [`Downloader::download_all`].
    pub async fn fetch_object(&self, object: &ObjectRef) -> Result<Vec<u8>, DownloadError> {
        let stop = Stop::new(&self.cancel);
        let stop = &stop;
        self.retry(stop, |n| async move {
            let url = self.object_url(n, &object.hash)?;
            let bytes = self.read_body(url, object.size, stop).await?;
            verify_object(&bytes, object)?;
            Ok(bytes)
        })
        .await
        .map_err(|e| {
            e.into_download(|reason| DownloadError::Failed {
                hash: object.hash,
                reason,
            })
        })
    }

    /// Downloads a mutable reference such as `current.json`; there is no hash
    /// to check, only the length limit.
    pub async fn fetch_url(&self, url: &Url, max_len: u64) -> Result<Vec<u8>, DownloadError> {
        let stop = Stop::new(&self.cancel);
        let stop = &stop;
        self.retry(stop, |_| self.read_body(url.clone(), max_len, stop))
            .await
            .map_err(|e| {
                e.into_download(|reason| DownloadError::FetchFailed {
                    url: redacted(url),
                    reason,
                })
            })
    }

    /// Like [`Downloader::fetch_url`], but sends `If-None-Match: etag` when
    /// given, and answers [`Conditional::NotModified`] on a `304`.
    pub async fn fetch_url_conditional(
        &self,
        url: &Url,
        max_len: u64,
        etag: Option<&str>,
    ) -> Result<Conditional, DownloadError> {
        let stop = Stop::new(&self.cancel);
        let stop = &stop;
        self.retry(stop, |_| {
            self.read_conditional(url.clone(), max_len, etag, stop)
        })
        .await
        .map_err(|e| {
            e.into_download(|reason| DownloadError::FetchFailed {
                url: redacted(url),
                reason,
            })
        })
    }

    fn object_url(&self, attempt: usize, hash: &Blake3Hash) -> Result<Url, url::ParseError> {
        self.storages[attempt % self.storages.len()].join(&object_key(hash))
    }

    /// Runs `op(n)` for `n = 0..MAX_ATTEMPTS` until it succeeds. A stop ends
    /// it at once, also during a backoff sleep.
    async fn retry<T, Fut>(
        &self,
        stop: &Stop,
        mut op: impl FnMut(usize) -> Fut,
    ) -> Result<T, AttemptError>
    where
        Fut: Future<Output = Result<T, AttemptError>>,
    {
        let mut n = 0;
        loop {
            if stop.is_set() {
                return Err(AttemptError::Cancelled);
            }
            match op(n).await {
                Ok(value) => return Ok(value),
                Err(e @ AttemptError::Cancelled) => return Err(e),
                Err(e) if n + 1 >= MAX_ATTEMPTS => return Err(e),
                Err(e) => {
                    tracing::debug!(attempt = n + 1, error = %e, "download attempt failed");
                    let factor = 1u32 << n;
                    stop.race(tokio::time::sleep(self.backoff.saturating_mul(factor)))
                        .await?;
                    n += 1;
                }
            }
        }
    }

    async fn read_body(
        &self,
        url: Url,
        max_len: u64,
        stop: &Stop,
    ) -> Result<Vec<u8>, AttemptError> {
        let resp = stop.race(self.http.get(url).send()).await??;
        read_success(resp, max_len, stop).await
    }

    async fn read_conditional(
        &self,
        url: Url,
        max_len: u64,
        etag: Option<&str>,
        stop: &Stop,
    ) -> Result<Conditional, AttemptError> {
        let mut request = self.http.get(url);
        if let Some(etag) = etag {
            request = request.header(IF_NONE_MATCH, etag);
        }
        let resp = stop.race(request.send()).await??;
        if etag.is_some() && resp.status() == StatusCode::NOT_MODIFIED {
            return Ok(Conditional::NotModified);
        }
        let etag = resp
            .headers()
            .get(ETAG)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let bytes = read_success(resp, max_len, stop).await?;
        Ok(Conditional::Fetched { bytes, etag })
    }

    async fn download_item(
        &self,
        item: &DownloadItem,
        reporter: &Reporter<'_>,
        stop: &Stop,
    ) -> Result<(), DownloadError> {
        let part = part_path(&item.dest);
        let part = &part;
        self.retry(stop, |n| async move {
            let url = self.object_url(n, &item.hash)?;
            let mut counted = 0;
            let result = self
                .attempt(item, part, url, reporter, &mut counted, stop)
                .await;
            if result.is_err() {
                // The retry counts the kept `.part` bytes again.
                reporter.sub(counted);
            }
            result
        })
        .await
        .map_err(|e| {
            e.into_download(|reason| DownloadError::Failed {
                hash: item.hash,
                reason,
            })
        })
    }

    async fn get(&self, url: Url, from: u64, stop: &Stop) -> Result<Response, AttemptError> {
        let mut request = self.http.get(url);
        if from > 0 {
            request = request.header(RANGE, format!("bytes={from}-"));
        }
        Ok(stop.race(request.send()).await??)
    }

    /// One attempt. `counted` is how many bytes of this item this attempt has
    /// added to the progress.
    async fn attempt(
        &self,
        item: &DownloadItem,
        part: &Path,
        url: Url,
        reporter: &Reporter<'_>,
        counted: &mut u64,
        stop: &Stop,
    ) -> Result<(), AttemptError> {
        if stop.is_set() {
            return Err(AttemptError::Cancelled);
        }
        if let Some(dir) = item.dest.parent() {
            fs::create_dir_all(dir).await.map_err(io_at(dir))?;
        }
        let mut hasher = Hasher::new();
        let mut have = 0u64;
        match fs::metadata(part).await {
            Ok(meta) if meta.len() <= item.size => {
                have = hash_existing(part, &mut hasher)
                    .await
                    .map_err(io_at(part))?;
                reporter.add(have);
                *counted += have;
            }
            Ok(_) => fs::remove_file(part).await.map_err(io_at(part))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io_at(part)(e)),
        }

        // A complete `.part` (a crash before the rename) needs no request.
        if !(have > 0 && have == item.size) {
            let mut resp = self.get(url.clone(), have, stop).await?;
            if resp.status() == StatusCode::RANGE_NOT_SATISFIABLE && have > 0 {
                fs::remove_file(part).await.map_err(io_at(part))?;
                reporter.sub(*counted);
                (hasher, have, *counted) = (Hasher::new(), 0, 0);
                resp = self.get(url, 0, stop).await?;
            }
            let append = match resp.status() {
                StatusCode::PARTIAL_CONTENT if have > 0 => {
                    let expected = format!("bytes {have}-");
                    let ok = resp
                        .headers()
                        .get(CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        .is_some_and(|v| v.starts_with(&expected));
                    if !ok {
                        return Err(AttemptError::ContentRange);
                    }
                    true
                }
                StatusCode::OK => {
                    // The server ignored the range: start over.
                    reporter.sub(*counted);
                    (hasher, have, *counted) = (Hasher::new(), 0, 0);
                    false
                }
                status => return Err(AttemptError::Status(status)),
            };

            let mut file = fs::OpenOptions::new()
                .create(true)
                .write(true)
                .append(append)
                .truncate(!append)
                .open(part)
                .await
                .map_err(io_at(part))?;
            let streamed = stream_into(
                &mut resp,
                (&mut file, part),
                (&mut hasher, &mut have),
                item.size,
                reporter,
                counted,
                stop,
            )
            .await;
            let flushed = file.flush().await.map_err(io_at(part));
            drop(file);
            if let Err(e @ AttemptError::TooLong(_)) = &streamed {
                let _ = fs::remove_file(part).await;
                tracing::debug!(error = %e, "discarded an oversized download");
            }
            // A cut body keeps its `.part` so that the next attempt resumes.
            streamed?;
            flushed?;
        }

        if have != item.size {
            return Err(AttemptError::Size {
                expected: item.size,
                actual: have,
            });
        }
        let (hash, _) = hasher.finalize();
        if hash != item.hash {
            fs::remove_file(part).await.map_err(io_at(part))?;
            return Err(AttemptError::Hash);
        }
        #[cfg(unix)]
        if item.executable {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(part, std::fs::Permissions::from_mode(0o755))
                .await
                .map_err(io_at(part))?;
        }
        fs::rename(part, &item.dest)
            .await
            .map_err(io_at(&item.dest))?;
        Ok(())
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = OsString::from(dest.as_os_str());
    name.push(".part");
    PathBuf::from(name)
}

/// Feeds a file into `hasher` and returns its length.
async fn hash_existing(path: &Path, hasher: &mut Hasher) -> io::Result<u64> {
    let mut file = fs::File::open(path).await?;
    let mut buf = vec![0u8; READ_BUF];
    let mut len = 0u64;
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            return Ok(len);
        }
        hasher.update(&buf[..n]);
        len += n as u64;
    }
}

async fn stream_into(
    resp: &mut Response,
    (file, part): (&mut fs::File, &Path),
    (hasher, have): (&mut Hasher, &mut u64),
    size: u64,
    reporter: &Reporter<'_>,
    counted: &mut u64,
    stop: &Stop,
) -> Result<(), AttemptError> {
    // Only the wait for the next chunk is raced; a chunk that arrived is
    // written and hashed before the next check.
    while let Some(chunk) = stop.race(resp.chunk()).await?? {
        let len = chunk.len() as u64;
        if *have + len > size {
            return Err(AttemptError::TooLong(size));
        }
        hasher.update(&chunk);
        file.write_all(&chunk).await.map_err(io_at(part))?;
        *have += len;
        *counted += len;
        reporter.add(len);
    }
    Ok(())
}

/// Collects the byte counts of all workers and publishes them, throttled.
struct Reporter<'a> {
    tx: &'a watch::Sender<Progress>,
    total: u64,
    done: AtomicU64,
    meter: Mutex<Meter>,
}

struct Meter {
    last_sent: Instant,
    /// `(time, done bytes)` over the speed window, oldest first.
    samples: VecDeque<(Instant, u64)>,
}

impl<'a> Reporter<'a> {
    fn new(tx: &'a watch::Sender<Progress>, total: u64) -> Self {
        let now = Instant::now();
        tx.send_replace(Progress {
            total_bytes: total,
            done_bytes: 0,
            bytes_per_sec: 0,
        });
        Self {
            tx,
            total,
            done: AtomicU64::new(0),
            meter: Mutex::new(Meter {
                last_sent: now,
                samples: VecDeque::from([(now, 0)]),
            }),
        }
    }

    fn add(&self, n: u64) {
        self.done.fetch_add(n, Ordering::Relaxed);
        self.publish(false);
    }

    fn sub(&self, n: u64) {
        self.done.fetch_sub(n, Ordering::Relaxed);
        self.publish(false);
    }

    /// Sends the current numbers, at most every [`PROGRESS_INTERVAL`] unless `force`.
    fn publish(&self, force: bool) {
        let mut meter = self.meter.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        if !force && now.duration_since(meter.last_sent) < PROGRESS_INTERVAL {
            return;
        }
        let done = self.done.load(Ordering::Relaxed);
        meter.samples.push_back((now, done));
        while meter.samples.len() > 1
            && meter
                .samples
                .front()
                .is_some_and(|(t, _)| now.duration_since(*t) > SPEED_WINDOW)
        {
            meter.samples.pop_front();
        }
        let bytes_per_sec = meter.samples.front().map_or(0, |(t, d)| {
            let millis = now.duration_since(*t).as_millis();
            (u128::from(done.saturating_sub(*d)) * 1000)
                .checked_div(millis)
                .map_or(0, |v| u64::try_from(v).unwrap_or(u64::MAX))
        });
        meter.last_sent = now;
        self.tx.send_replace(Progress {
            total_bytes: self.total,
            done_bytes: done,
            bytes_per_sec,
        });
    }
}
