// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use equil_core::cancel::CancelToken;
use equil_core::download::{DownloadError, DownloadItem, Downloader, Progress};
use equil_core::instance::PlayPhase;
use equil_format::hash::{Blake3Hash, hash_bytes};
use equil_format::manifest::ObjectRef;
use tempfile::TempDir;
use tokio::sync::watch;
use url::Url;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Correct,
    /// The first request of every object returns a flipped byte.
    CorruptOnce,
    /// Every request returns a flipped byte.
    CorruptAlways,
    /// The first `n` requests of every object answer 500.
    Fail(usize),
    /// The first request of every object is cut halfway.
    CutOnce,
    /// Like `CutOnce`, and `Range` is ignored: 200 with the whole body.
    CutOnceIgnoreRange,
    NotFound,
    /// Any request with a `Range` header answers 416.
    RangeRefused,
    /// A request without `Range` gets half of the body, then nothing for a
    /// long time. A request with `Range` is answered normally.
    SlowBody,
}

struct Fault {
    objects: HashMap<String, Vec<u8>>,
    mode: Mode,
    /// Requests per object name.
    seen: Mutex<HashMap<String, usize>>,
    /// The `Range` header of every request that had one.
    ranges: Mutex<Vec<String>>,
}

async fn object(
    State(fault): State<Arc<Fault>>,
    Path((prefix, name)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    assert_eq!(&name[..2], prefix);
    let Some(data) = fault.objects.get(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let nth = {
        let mut seen = fault.seen.lock().unwrap();
        let count = seen.entry(name).or_default();
        *count += 1;
        *count
    };
    let range = headers
        .get(header::RANGE)
        .map(|v| v.to_str().unwrap().to_owned());
    if let Some(r) = &range {
        fault.ranges.lock().unwrap().push(r.clone());
    }
    let first = nth == 1;
    match fault.mode {
        Mode::NotFound => return StatusCode::NOT_FOUND.into_response(),
        Mode::RangeRefused if range.is_some() => {
            return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
        }
        Mode::Fail(n) if nth <= n => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Mode::CorruptOnce if first => return corrupt(data),
        Mode::CorruptAlways => return corrupt(data),
        Mode::CutOnce | Mode::CutOnceIgnoreRange if first => return cut(data),
        Mode::SlowBody if range.is_none() => return stall(data),
        _ => {}
    }
    let honor = fault.mode != Mode::CutOnceIgnoreRange;
    let start = range
        .filter(|_| honor)
        .and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok());
    match start {
        Some(from) if from >= data.len() => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
        Some(from) => (
            StatusCode::PARTIAL_CONTENT,
            [(
                header::CONTENT_RANGE,
                format!("bytes {from}-{}/{}", data.len() - 1, data.len()),
            )],
            data[from..].to_vec(),
        )
            .into_response(),
        None => data.clone().into_response(),
    }
}

fn corrupt(data: &[u8]) -> Response {
    let mut bad = data.to_vec();
    bad[0] ^= 0xff;
    bad.into_response()
}

/// Sends half of the body, then breaks the connection.
fn cut(data: &[u8]) -> Response {
    let half = Bytes::copy_from_slice(&data[..data.len() / 2]);
    let stream = futures::stream::unfold(0, move |step| {
        let half = half.clone();
        async move {
            match step {
                0 => Some((Ok::<_, io::Error>(half), 1)),
                1 => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    Some((Err(io::Error::other("cut")), 2))
                }
                _ => None,
            }
        }
    });
    Response::builder()
        .header(header::CONTENT_LENGTH, data.len())
        .body(Body::from_stream(stream))
        .unwrap()
}

/// Sends half of the body, then stalls.
fn stall(data: &[u8]) -> Response {
    let half = Bytes::copy_from_slice(&data[..data.len() / 2]);
    let stream = futures::stream::unfold(0, move |step| {
        let half = half.clone();
        async move {
            match step {
                0 => Some((Ok::<_, io::Error>(half), 1)),
                1 => {
                    tokio::time::sleep(Duration::from_secs(60)).await;
                    None
                }
                _ => None,
            }
        }
    });
    Response::builder()
        .header(header::CONTENT_LENGTH, data.len())
        .body(Body::from_stream(stream))
        .unwrap()
}

struct Server {
    url: Url,
    fault: Arc<Fault>,
}

async fn serve(objects: &[Vec<u8>], mode: Mode) -> Server {
    let fault = Arc::new(Fault {
        objects: objects
            .iter()
            .map(|d| (hash_bytes(d).to_string(), d.clone()))
            .collect(),
        mode,
        seen: Mutex::default(),
        ranges: Mutex::default(),
    });
    let app = Router::new()
        .route("/objects/{hh}/{hash}", get(object))
        .with_state(fault.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Server { url, fault }
}

fn data(seed: u32, len: usize) -> Vec<u8> {
    (0..len as u32)
        .map(|i| (i.wrapping_mul(31).wrapping_add(seed.wrapping_mul(7919)) % 251) as u8)
        .collect()
}

fn item(dir: &TempDir, name: &str, bytes: &[u8]) -> DownloadItem {
    DownloadItem {
        hash: hash_bytes(bytes),
        size: bytes.len() as u64,
        dest: dir.path().join(name),
        executable: false,
    }
}

fn downloader(servers: &[&Server], parallel: usize) -> Downloader {
    Downloader::new(servers.iter().map(|s| s.url.clone()).collect(), parallel)
        .unwrap()
        .with_backoff(Duration::from_millis(1))
}

async fn run(dl: &Downloader, items: Vec<DownloadItem>) -> (Result<(), DownloadError>, Progress) {
    let (tx, rx) = watch::channel(Progress::default());
    let result = dl.download_all(items, &tx).await;
    let last = *rx.borrow();
    (result, last)
}

fn part(item: &DownloadItem) -> PathBuf {
    let mut name = item.dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

#[tokio::test]
async fn thirty_objects_in_parallel() {
    let objects: Vec<Vec<u8>> = (0..30).map(|i| data(i, 1000 + i as usize * 37)).collect();
    let server = serve(&objects, Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let items: Vec<_> = objects
        .iter()
        .enumerate()
        .map(|(i, d)| item(&dir, &format!("sub/dir{i}/f{i}.bin"), d))
        .collect();
    let total: u64 = items.iter().map(|i| i.size).sum();

    let (result, last) = run(&downloader(&[&server], 4), items.clone()).await;
    result.unwrap();

    assert_eq!(last.total_bytes, total);
    assert_eq!(last.done_bytes, total);
    for (item, bytes) in items.iter().zip(&objects) {
        assert_eq!(&fs::read(&item.dest).unwrap(), bytes);
        assert!(!part(item).exists());
    }
}

#[tokio::test]
async fn no_items_is_fine_and_zero_size_object_works() {
    let empty = Vec::new();
    let server = serve(std::slice::from_ref(&empty), Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let dl = downloader(&[&server], 0);
    run(&dl, Vec::new()).await.0.unwrap();

    let it = item(&dir, "empty", &empty);
    let (result, last) = run(&dl, vec![it.clone()]).await;
    result.unwrap();
    assert_eq!(last.total_bytes, 0);
    assert!(fs::read(&it.dest).unwrap().is_empty());
}

#[tokio::test]
async fn corrupted_body_is_retried() {
    let objects = vec![data(1, 5000), data(2, 6000)];
    let server = serve(&objects, Mode::CorruptOnce).await;
    let dir = TempDir::new().unwrap();
    let items: Vec<_> = objects
        .iter()
        .enumerate()
        .map(|(i, d)| item(&dir, &format!("f{i}"), d))
        .collect();
    let total: u64 = items.iter().map(|i| i.size).sum();

    let (result, last) = run(&downloader(&[&server], 2), items.clone()).await;
    result.unwrap();

    assert_eq!(last.done_bytes, total, "a discarded attempt is not counted");
    for (item, bytes) in items.iter().zip(&objects) {
        assert_eq!(&fs::read(&item.dest).unwrap(), bytes);
    }
    assert!(server.fault.seen.lock().unwrap().values().all(|n| *n == 2));
}

#[tokio::test]
async fn server_errors_twice_then_success() {
    let objects = vec![data(3, 4000)];
    let server = serve(&objects, Mode::Fail(2)).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);

    let (result, _) = run(&downloader(&[&server], 1), vec![it.clone()]).await;
    result.unwrap();
    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
}

#[tokio::test]
async fn cut_body_is_resumed_with_range() {
    let objects = vec![data(4, 100_000)];
    let server = serve(&objects, Mode::CutOnce).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);

    let (result, last) = run(&downloader(&[&server], 1), vec![it.clone()]).await;
    result.unwrap();

    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
    assert_eq!(last.done_bytes, it.size);
    let ranges = server.fault.ranges.lock().unwrap();
    assert_eq!(ranges.len(), 1, "{ranges:?}");
    let from: u64 = ranges[0]
        .strip_prefix("bytes=")
        .unwrap()
        .strip_suffix('-')
        .unwrap()
        .parse()
        .unwrap();
    assert!(from > 0 && from < it.size);
}

#[tokio::test]
async fn ignored_range_restarts_the_file() {
    let objects = vec![data(5, 100_000)];
    let server = serve(&objects, Mode::CutOnceIgnoreRange).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);

    let (result, last) = run(&downloader(&[&server], 1), vec![it.clone()]).await;
    result.unwrap();

    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
    assert_eq!(last.done_bytes, it.size);
    assert_eq!(server.fault.ranges.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn stale_part_with_wrong_bytes_is_downloaded_again() {
    let objects = vec![data(6, 50_000)];
    let server = serve(&objects, Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);
    fs::write(part(&it), b"garbage").unwrap();

    let (result, last) = run(&downloader(&[&server], 1), vec![it.clone()]).await;
    result.unwrap();

    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
    assert!(!part(&it).exists());
    assert_eq!(last.done_bytes, it.size);
}

#[tokio::test]
async fn oversized_part_is_discarded() {
    let objects = vec![data(7, 3000)];
    let server = serve(&objects, Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);
    fs::write(part(&it), data(8, 9000)).unwrap();

    run(&downloader(&[&server], 1), vec![it.clone()])
        .await
        .0
        .unwrap();
    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
    assert!(server.fault.ranges.lock().unwrap().is_empty());
}

#[tokio::test]
async fn correct_part_prefix_is_resumed_and_counted() {
    let objects = vec![data(9, 40_000)];
    let server = serve(&objects, Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);
    fs::write(part(&it), &objects[0][..10_000]).unwrap();

    let (result, last) = run(&downloader(&[&server], 1), vec![it.clone()]).await;
    result.unwrap();

    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
    assert_eq!(last.done_bytes, it.size);
    assert_eq!(*server.fault.ranges.lock().unwrap(), ["bytes=10000-"]);
}

#[tokio::test]
async fn complete_part_needs_no_request() {
    let objects = vec![data(10, 8000)];
    let server = serve(&objects, Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);
    fs::write(part(&it), &objects[0]).unwrap();

    run(&downloader(&[&server], 1), vec![it.clone()])
        .await
        .0
        .unwrap();
    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
    assert!(server.fault.seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn second_storage_serves_after_a_404() {
    let objects = vec![data(11, 4000), data(12, 4500)];
    let broken = serve(&objects, Mode::NotFound).await;
    let good = serve(&objects, Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let items: Vec<_> = objects
        .iter()
        .enumerate()
        .map(|(i, d)| item(&dir, &format!("f{i}"), d))
        .collect();

    run(&downloader(&[&broken, &good], 2), items.clone())
        .await
        .0
        .unwrap();
    for (item, bytes) in items.iter().zip(&objects) {
        assert_eq!(&fs::read(&item.dest).unwrap(), bytes);
    }
    assert_eq!(good.fault.seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn every_storage_failing_reports_the_object() {
    let objects: Vec<Vec<u8>> = (0..5).map(|i| data(20 + i, 2000)).collect();
    let a = serve(&objects, Mode::NotFound).await;
    let b = serve(&objects, Mode::Fail(100)).await;
    let dir = TempDir::new().unwrap();
    let items: Vec<_> = objects
        .iter()
        .enumerate()
        .map(|(i, d)| item(&dir, &format!("f{i}"), d))
        .collect();

    let (result, _) = run(&downloader(&[&a, &b], 2), items.clone()).await;
    match result {
        Err(DownloadError::Failed { hash, reason }) => {
            assert!(items.iter().any(|i| i.hash == hash));
            assert!(reason.contains("404") || reason.contains("500"), "{reason}");
        }
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[tokio::test]
async fn empty_storage_list_is_rejected() {
    assert!(matches!(
        Downloader::new(Vec::new(), 4),
        Err(DownloadError::NoStorage)
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn executable_bit_is_set() {
    use std::os::unix::fs::PermissionsExt;

    let objects = vec![data(13, 2000), data(14, 2000)];
    let server = serve(&objects, Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let mut exec = item(&dir, "bin/run", &objects[0]);
    exec.executable = true;
    let plain = item(&dir, "plain", &objects[1]);

    run(
        &downloader(&[&server], 2),
        vec![exec.clone(), plain.clone()],
    )
    .await
    .0
    .unwrap();
    let mode = |p: &PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&exec.dest), 0o755);
    assert_ne!(mode(&plain.dest) & 0o111, 0o111);
}

#[tokio::test]
async fn fetch_object_verifies() {
    let bytes = data(15, 3000);
    let hash: Blake3Hash = hash_bytes(&bytes);
    let good = serve(std::slice::from_ref(&bytes), Mode::Correct).await;
    let object = ObjectRef {
        hash,
        size: bytes.len() as u64,
    };
    assert_eq!(
        downloader(&[&good], 1).fetch_object(&object).await.unwrap(),
        bytes
    );

    let bad = serve(std::slice::from_ref(&bytes), Mode::CorruptAlways).await;
    let err = downloader(&[&bad], 1)
        .fetch_object(&object)
        .await
        .unwrap_err();
    assert!(matches!(err, DownloadError::Failed { hash: h, .. } if h == hash));

    let wrong_size = ObjectRef {
        hash,
        size: bytes.len() as u64 - 1,
    };
    assert!(
        downloader(&[&good], 1)
            .fetch_object(&wrong_size)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn fetch_url_limits_the_length() {
    let bytes = data(16, 3000);
    let server = serve(std::slice::from_ref(&bytes), Mode::Correct).await;
    let url = server
        .url
        .join(&equil_format::storage::object_key(&hash_bytes(&bytes)))
        .unwrap();
    let dl = downloader(&[&server], 1);
    assert_eq!(dl.fetch_url(&url, 3000).await.unwrap(), bytes);
    assert!(matches!(
        dl.fetch_url(&url, 2999).await,
        Err(DownloadError::FetchFailed { .. })
    ));
}

#[tokio::test]
async fn a_failed_fetch_url_does_not_show_the_query() {
    let server = serve(&[], Mode::Correct).await;
    let dl = downloader(&[&server], 1);
    // One URL the server answers with 404, one nothing listens on.
    let dead = {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap()
    };
    for base in [&server.url, &dead] {
        let url = base
            .join("test/current.json?key=secret-value#frag")
            .unwrap();
        let error = dl.fetch_url(&url, 1000).await.unwrap_err();
        assert!(matches!(error, DownloadError::FetchFailed { .. }));
        for shown in [error.to_string(), format!("{error:?}")] {
            assert!(!shown.contains("secret-value"), "{shown}");
            assert!(!shown.contains("frag"), "{shown}");
            assert!(shown.contains("test/current.json"), "{shown}");
        }
    }
}

#[tokio::test]
async fn refused_range_restarts_within_the_attempt() {
    let objects = vec![data(17, 20_000)];
    let server = serve(&objects, Mode::RangeRefused).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "f", &objects[0]);
    fs::write(part(&it), &objects[0][..5000]).unwrap();

    let (result, last) = run(&downloader(&[&server], 1), vec![it.clone()]).await;
    result.unwrap();

    assert_eq!(fs::read(&it.dest).unwrap(), objects[0]);
    assert_eq!(last.done_bytes, it.size);
    assert_eq!(server.fault.seen.lock().unwrap().values().sum::<usize>(), 2);
}

/// Waits until the `.part` of `item` has bytes.
async fn wait_for_part(item: &DownloadItem) {
    for _ in 0..250 {
        if fs::metadata(part(item)).is_ok_and(|m| m.len() > 0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no bytes reached {}", part(item).display());
}

#[tokio::test]
async fn a_cancel_mid_body_keeps_the_part_and_the_next_run_resumes_it() {
    let bytes = data(1, 200_000);
    let server = serve(std::slice::from_ref(&bytes), Mode::SlowBody).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "big.bin", &bytes);
    let cancel = CancelToken::new();
    let dl = downloader(&[&server], 1).with_cancel(cancel.clone());
    let task = tokio::spawn({
        let items = vec![it.clone()];
        async move { run(&dl, items).await }
    });
    wait_for_part(&it).await;

    let cancelled_at = std::time::Instant::now();
    cancel.cancel();
    let (result, _) = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap_or_else(|_| panic!("the cancel was not honoured"))
        .unwrap();
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
    assert!(cancelled_at.elapsed() < Duration::from_secs(1));
    let kept = fs::metadata(part(&it)).unwrap().len();
    assert!(kept > 0 && kept < it.size, "{kept}");
    assert!(!it.dest.exists());

    let dl = downloader(&[&server], 1);
    let (result, _) = run(&dl, vec![it.clone()]).await;
    result.unwrap();
    assert_eq!(fs::read(&it.dest).unwrap(), bytes);
    assert!(!part(&it).exists());
    assert_eq!(
        *server.fault.ranges.lock().unwrap(),
        vec![format!("bytes={kept}-")]
    );
}

#[tokio::test]
async fn the_phase_is_downloading_while_items_load_and_checking_after() {
    let bytes = data(3, 200_000);
    let server = serve(std::slice::from_ref(&bytes), Mode::SlowBody).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "big.bin", &bytes);
    let cancel = CancelToken::new();
    let (phase_tx, phase) = watch::channel(PlayPhase::Preparing);
    let dl = downloader(&[&server], 1)
        .with_cancel(cancel.clone())
        .with_phase(phase_tx);
    let task = tokio::spawn({
        let items = vec![it.clone()];
        async move { run(&dl, items).await }
    });
    wait_for_part(&it).await;
    assert_eq!(*phase.borrow(), PlayPhase::Downloading);

    // The server stalls the body, so the item only ends with the cancel.
    cancel.cancel();
    let (result, _) = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap_or_else(|_| panic!("the cancel was not honoured"))
        .unwrap();
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
    assert_eq!(*phase.borrow(), PlayPhase::Checking);

    // A finished run ends in `Checking` too; the range request resumes.
    let (phase_tx, phase) = watch::channel(PlayPhase::Preparing);
    let dl = downloader(&[&server], 1).with_phase(phase_tx);
    let (result, _) = run(&dl, vec![it.clone()]).await;
    result.unwrap();
    assert_eq!(fs::read(&it.dest).unwrap(), bytes);
    assert_eq!(*phase.borrow(), PlayPhase::Checking);
}

#[tokio::test]
async fn a_token_cancelled_before_the_start_sends_no_request() {
    let bytes = data(2, 5000);
    let server = serve(std::slice::from_ref(&bytes), Mode::Correct).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "a.bin", &bytes);
    let cancel = CancelToken::new();
    cancel.cancel();
    let dl = downloader(&[&server], 4).with_cancel(cancel);

    let (result, _) = run(&dl, vec![it.clone()]).await;
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
    let object = ObjectRef {
        hash: it.hash,
        size: it.size,
    };
    assert!(matches!(
        dl.fetch_object(&object).await,
        Err(DownloadError::Cancelled)
    ));
    let url = server.url.join("anything").unwrap();
    assert!(matches!(
        dl.fetch_url(&url, 100).await,
        Err(DownloadError::Cancelled)
    ));
    assert!(server.fault.seen.lock().unwrap().is_empty());
    assert!(!part(&it).exists());
    assert!(!it.dest.exists());
}

#[tokio::test]
async fn a_cancel_ends_a_backoff_sleep() {
    let bytes = data(3, 5000);
    let server = serve(std::slice::from_ref(&bytes), Mode::Fail(100)).await;
    let dir = TempDir::new().unwrap();
    let it = item(&dir, "a.bin", &bytes);
    let cancel = CancelToken::new();
    let dl = downloader(&[&server], 1)
        .with_backoff(Duration::from_secs(30))
        .with_cancel(cancel.clone());
    let task = tokio::spawn(async move { run(&dl, vec![it]).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    cancel.cancel();
    let (result, _) = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap_or_else(|_| panic!("the backoff sleep was not interrupted"))
        .unwrap();
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_cancel_stops_every_worker_before_it_returns() {
    let objects: Vec<Vec<u8>> = (0..4).map(|i| data(10 + i, 100_000)).collect();
    let server = serve(&objects, Mode::SlowBody).await;
    let dir = TempDir::new().unwrap();
    let items: Vec<_> = objects
        .iter()
        .enumerate()
        .map(|(i, d)| item(&dir, &format!("f{i}.bin"), d))
        .collect();
    let cancel = CancelToken::new();
    let dl = downloader(&[&server], 4).with_cancel(cancel.clone());
    let task = tokio::spawn({
        let items = items.clone();
        async move { run(&dl, items).await }
    });
    for it in &items {
        wait_for_part(it).await;
    }
    cancel.cancel();
    let (result, _) = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap_or_else(|_| panic!("the cancel was not honoured"))
        .unwrap();
    assert!(
        matches!(result, Err(DownloadError::Cancelled)),
        "{result:?}"
    );
    for it in &items {
        assert!(fs::metadata(part(it)).unwrap().len() > 0);
        assert!(!it.dest.exists());
    }
}
