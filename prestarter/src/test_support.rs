//! Helpers shared by the tests: a localhost HTTP server for `/meta` and for
//! files under a temp dir, builders for signed release fixtures, and (Unix)
//! stub launcher scripts.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use equil_api::SPEC_VERSION;
use equil_format::hash::{Blake3Hash, hash_bytes};
use equil_format::platform::Platform;
use equil_format::release::{Artifact, ArtifactKind, ReleaseManifest};
use equil_format::sign::SecretKey;
use equil_format::signed_ref::SignedRef;
use equil_format::storage::{RELEASE_REF_KEY, object_key};
use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::config::{Branding, Config};
use crate::model::Lang;

/// A fixed key, the project's signing key in the tests.
pub fn key() -> SecretKey {
    // 32 zero bytes.
    SecretKey::from_base64("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=").unwrap()
}

/// A config that trusts `key()` and talks to `backend_url`.
pub fn config(backend_url: Url) -> Config {
    Config {
        project_name: "equilauncher".to_owned(),
        backend_url,
        public_keys: vec![key().public_key()],
        lang: Lang::En,
        branding: Branding::default(),
    }
}

/// A second fixed key, trusted by nobody.
pub fn other_key() -> SecretKey {
    // 32 bytes of 0xff.
    SecretKey::from_base64("//////////////////////////////////////////8=").unwrap()
}

pub fn artifact(kind: ArtifactKind, platform: Platform, file_name: &str, bytes: &[u8]) -> Artifact {
    Artifact {
        kind,
        os: platform.os,
        arch: platform.arch,
        file_name: file_name.to_owned(),
        hash: hash_bytes(bytes),
        size: bytes.len() as u64,
    }
}

/// `GET /meta` body. `launcher` is `(required_build, release_url)`.
pub fn meta_json(storages: &[Url], launcher: Option<(i64, &Url)>) -> String {
    let storage = storages
        .iter()
        .map(|u| format!("\"{u}\""))
        .collect::<Vec<_>>()
        .join(",");
    let launcher = launcher
        .map(|(build, url)| {
            format!(r#","launcher":{{"required_build":{build},"release_url":"{url}"}}"#)
        })
        .unwrap_or_default();
    format!(
        r#"{{"spec_version":{SPEC_VERSION},"project":{{"name":"test"}},"storage":[{storage}]{launcher}}}"#
    )
}

/// Stores the manifest as an object and a ref signed by `key` at
/// `launcher/current.json`; returns the ref's URL.
pub fn publish(server: &TestServer, key: &SecretKey, manifest: &ReleaseManifest) -> Url {
    let bytes = manifest.to_json();
    server.put(&object_key(&hash_bytes(&bytes)), bytes.clone());
    let signed = SignedRef::create(&bytes, key);
    server.put(RELEASE_REF_KEY, signed.to_json());
    server.url().join(RELEASE_REF_KEY).unwrap()
}

/// Stores `bytes` as an object; returns its hash.
pub fn put_object(server: &TestServer, bytes: &[u8]) -> Blake3Hash {
    let hash = hash_bytes(bytes);
    server.put(&object_key(&hash), bytes.to_vec());
    hash
}

/// What the server saw of one request.
#[derive(Debug, Clone)]
pub struct Recorded {
    pub path: String,
    /// Lowercase header names.
    pub headers: Vec<(String, String)>,
}

impl Recorded {
    pub fn has_header(&self, name: &str) -> bool {
        self.headers.iter().any(|(n, _)| n == name)
    }
}

#[derive(Default)]
struct State {
    meta: Option<String>,
    failing: HashSet<String>,
    slow: HashMap<String, Duration>,
    requests: Vec<Recorded>,
}

/// An HTTP/1.1 server on localhost: `/meta` from a string, everything else
/// from files under a temp dir.
pub struct TestServer {
    addr: std::net::SocketAddr,
    dir: tempfile::TempDir,
    state: Arc<Mutex<State>>,
}

impl TestServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(Mutex::new(State::default()));
        let root = dir.path().to_path_buf();
        let shared = state.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, root.clone(), shared.clone()));
            }
        });
        Self { addr, dir, state }
    }

    /// The root URL, ending with `/`.
    pub fn url(&self) -> Url {
        Url::parse(&format!("http://{}/", self.addr)).unwrap()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn set_meta(&self, body: &str) {
        self.state().meta = Some(body.to_owned());
    }

    /// Writes `key` (a `/`-separated path) under the served dir.
    pub fn put(&self, key: &str, bytes: Vec<u8>) {
        let path = self.dir.path().join(key);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// Answers `path` (with the leading `/`) with HTTP 500 from now on.
    pub fn fail(&self, path: &str) {
        self.state().failing.insert(path.to_owned());
    }

    /// Sends half of `path`, waits `delay`, sends the rest.
    pub fn slow(&self, path: &str, delay: Duration) {
        self.state().slow.insert(path.to_owned(), delay);
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.state().requests.clone()
    }

    pub fn requests_for(&self, path: &str) -> usize {
        self.requests().iter().filter(|r| r.path == path).count()
    }
}

async fn serve(mut stream: TcpStream, root: PathBuf, state: Arc<Mutex<State>>) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let mut lines = head.split("\r\n");
    let path = lines
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .unwrap_or("/")
        .to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();

    let (meta, failing, slow) = {
        let mut s = state.lock().unwrap();
        s.requests.push(Recorded {
            path: path.clone(),
            headers,
        });
        (
            s.meta.clone(),
            s.failing.contains(&path),
            s.slow.get(&path).copied(),
        )
    };
    let body = if failing {
        return respond(&mut stream, "500 Internal Server Error", &[], None).await;
    } else if path == "/meta" {
        meta.map(String::into_bytes)
    } else {
        std::fs::read(root.join(path.trim_start_matches('/'))).ok()
    };
    match body {
        Some(body) => respond(&mut stream, "200 OK", &body, slow).await,
        None => respond(&mut stream, "404 Not Found", &[], None).await,
    }
}

async fn respond(stream: &mut TcpStream, status: &str, body: &[u8], slow: Option<Duration>) {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
        body.len()
    );
    // The client may hang up early; there is nothing to do about it here.
    let _ = stream.write_all(head.as_bytes()).await;
    match slow {
        Some(delay) => {
            let (first, rest) = body.split_at(body.len() / 2);
            let _ = stream.write_all(first).await;
            let _ = stream.flush().await;
            tokio::time::sleep(delay).await;
            let _ = stream.write_all(rest).await;
        }
        None => {
            let _ = stream.write_all(body).await;
        }
    }
    let _ = stream.shutdown().await;
}

#[cfg(unix)]
pub use unix::{launch, stub_script, write_executable};

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use crate::link::{Launched, LinkError, start_launcher};

    /// Writing an executable while another thread forks makes the exec of
    /// that file fail with "text file busy". Writes and launches take turns.
    static EXEC_GUARD: Mutex<()> = Mutex::new(());

    fn guard() -> std::sync::MutexGuard<'static, ()> {
        EXEC_GUARD
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn write_executable(path: &Path, content: &str) {
        let _guard = guard();
        fs::write(path, content).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A `/bin/sh` script `name` in `dir` with `body`.
    pub fn stub_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        write_executable(&path, &format!("#!/bin/sh\n{body}"));
        path
    }

    pub fn launch(path: &Path, debug: bool) -> Result<Launched, LinkError> {
        let _guard = guard();
        start_launcher(path, debug)
    }
}
