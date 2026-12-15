// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::io::Cursor;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::get;
use equil_core::data_dir::Layout;
use equil_core::skins::Skins;
use image::{ImageFormat, Rgba, RgbaImage};
use tempfile::TempDir;
use tokio::task::JoinHandle;
use url::Url;
use uuid::Uuid;

fn png(shade: u8) -> Vec<u8> {
    let img = RgbaImage::from_pixel(64, 64, Rgba([shade, 0, 0, 255]));
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

struct Server {
    hits: Arc<AtomicUsize>,
    base: Url,
    task: JoinHandle<()>,
}

#[derive(Clone)]
struct Shared {
    hits: Arc<AtomicUsize>,
    body: Arc<Vec<u8>>,
}

async fn skin_handler(State(s): State<Shared>) -> impl IntoResponse {
    s.hits.fetch_add(1, Ordering::SeqCst);
    (
        [(header::CONTENT_TYPE, "image/png")],
        s.body.as_ref().clone(),
    )
}

async fn missing(State(s): State<Shared>) -> impl IntoResponse {
    s.hits.fetch_add(1, Ordering::SeqCst);
    StatusCode::NOT_FOUND
}

async fn serve(body: Vec<u8>) -> Server {
    let hits = Arc::new(AtomicUsize::new(0));
    let shared = Shared {
        hits: hits.clone(),
        body: Arc::new(body),
    };
    let app = Router::new()
        .route("/skin.png", get(skin_handler))
        .route("/gone.png", get(missing))
        .with_state(shared);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr: SocketAddr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    Server {
        hits,
        base: Url::parse(&format!("http://{addr}/")).unwrap(),
        task,
    }
}

fn data() -> (TempDir, Layout) {
    let dir = tempfile::tempdir().unwrap();
    let layout = Layout::new(dir.path());
    (dir, layout)
}

#[tokio::test]
async fn the_first_fetch_caches_and_a_second_call_does_not_fetch() {
    let server = serve(png(10)).await;
    let (dir, layout) = data();
    let skins = Skins::new(&layout).unwrap();
    let uuid = Uuid::from_u128(1);
    let url = server.base.join("skin.png").unwrap();

    assert_eq!(skins.skin(uuid, Some(&url)).await, Some(png(10)));
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
    assert_eq!(skins.skin(uuid, Some(&url)).await, Some(png(10)));
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);

    let cached = dir.path().join("skins").join(format!("{uuid}.png"));
    assert_eq!(std::fs::read(cached).unwrap(), png(10));
    let url_file = dir.path().join("skins").join(format!("{uuid}.url"));
    assert_eq!(std::fs::read_to_string(url_file).unwrap(), url.as_str());
}

#[tokio::test]
async fn a_changed_url_fetches_the_new_skin_once_in_the_same_run() {
    let first = serve(png(10)).await;
    let second = serve(png(20)).await;
    let (_dir, layout) = data();
    let skins = Skins::new(&layout).unwrap();
    let uuid = Uuid::new_v4();
    let old = first.base.join("skin.png").unwrap();
    let new = second.base.join("skin.png").unwrap();

    assert_eq!(skins.skin(uuid, Some(&old)).await, Some(png(10)));
    let (left, right) = tokio::join!(skins.skin(uuid, Some(&new)), skins.skin(uuid, Some(&new)));
    assert_eq!(left, Some(png(20)));
    assert_eq!(right, Some(png(20)));
    assert_eq!(second.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_stopped_server_gives_the_cache() {
    let server = serve(png(20)).await;
    let (_dir, layout) = data();
    let uuid = Uuid::from_u128(2);
    let url = server.base.join("skin.png").unwrap();
    assert_eq!(
        Skins::new(&layout).unwrap().skin(uuid, Some(&url)).await,
        Some(png(20))
    );

    server.task.abort();
    let _ = server.task.await;
    // A new run: the skin is requested again, fails and the cache answers.
    let next_run = Skins::new(&layout).unwrap();
    assert_eq!(next_run.skin(uuid, Some(&url)).await, Some(png(20)));
}

#[tokio::test]
async fn no_cache_and_no_server_gives_none() {
    let server = serve(png(20)).await;
    let (_dir, layout) = data();
    let url = server.base.join("gone.png").unwrap();
    let skins = Skins::new(&layout).unwrap();
    assert_eq!(skins.skin(Uuid::from_u128(3), Some(&url)).await, None);
}

#[tokio::test]
async fn none_removes_the_cache() {
    let server = serve(png(30)).await;
    let (dir, layout) = data();
    let skins = Skins::new(&layout).unwrap();
    let uuid = Uuid::from_u128(4);
    let url = server.base.join("skin.png").unwrap();
    assert!(skins.skin(uuid, Some(&url)).await.is_some());

    assert_eq!(skins.skin(uuid, None).await, None);
    let skins_dir = dir.path().join("skins");
    assert!(!skins_dir.join(format!("{uuid}.png")).exists());
    assert!(!skins_dir.join(format!("{uuid}.url")).exists());
    // Removing what is not there is fine.
    assert_eq!(skins.skin(uuid, None).await, None);
}

#[tokio::test]
async fn a_body_that_is_not_a_png_is_not_cached() {
    let server = serve(b"<html>not a skin</html>".to_vec()).await;
    let (_dir, layout) = data();
    let skins = Skins::new(&layout).unwrap();
    let url = server.base.join("skin.png").unwrap();
    assert_eq!(skins.skin(Uuid::from_u128(5), Some(&url)).await, None);
}

#[tokio::test]
async fn an_oversized_body_is_not_cached() {
    let server = serve(vec![0u8; 1024 * 1024 + 1]).await;
    let (_dir, layout) = data();
    let skins = Skins::new(&layout).unwrap();
    let url = server.base.join("skin.png").unwrap();
    assert_eq!(skins.skin(Uuid::from_u128(6), Some(&url)).await, None);
}
