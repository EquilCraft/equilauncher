//! The in-memory demo backend behind `serve --memory`: the launcher API of
//! `docs/openapi.yaml` over a storage directory made by `publish`, with game
//! sessions and a small Yggdrasil section (see the `yggdrasil` module). It accepts any
//! password and keeps everything in memory; it is not for production.

mod auth;
mod profiles;
mod sessions;
mod state;
mod storage;
mod yggdrasil;

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::http::StatusCode;
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use equil_api::wire::{ErrorBody, code};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tower_http::services::ServeDir;
use url::Url;

use state::AppState;

#[derive(Debug, Clone)]
pub struct ServeOptions {
    /// A storage directory made by `publish`.
    pub storage_dir: PathBuf,
    /// Port 0 picks a free port; see [`RunningServer::base_url`].
    pub bind: SocketAddr,
    /// One more login step after the username and password.
    pub extra_step: Option<ExtraStep>,
    pub access_ttl: Duration,
    /// Lifetime of a game session, also the `expires_in` of `extend`.
    pub session_ttl: Duration,
    /// Usernames that see test profiles and may play them.
    pub testers: BTreeSet<String>,
    /// How long the key in a test profile's `manifest_url` works.
    pub ref_key_ttl: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ExtraStep {
    /// A form with a `code` field.
    Form,
    /// A browser step, confirmed by opening its URL.
    External,
}

#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        addr: SocketAddr,
        #[source]
        source: std::io::Error,
    },
    #[error("cannot read the listen address: {0}")]
    LocalAddr(#[source] std::io::Error),
    #[error("the server address is not a valid URL: {0}")]
    BaseUrl(#[from] url::ParseError),
}

/// A running demo backend. It stops on [`shutdown`](Self::shutdown) or drop.
#[derive(Debug)]
pub struct RunningServer {
    /// The root URL, always ending with `/`.
    pub base_url: Url,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<()>>,
}

impl RunningServer {
    /// Stops accepting requests and waits until the server has finished.
    pub async fn shutdown(mut self) {
        if let Some(stop) = self.stop.take() {
            // The receiver is gone only if the server already ended.
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            // A join error means the task panicked or was aborted; either way
            // the server is down.
            let _ = task.await;
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub async fn spawn(options: ServeOptions) -> Result<RunningServer, ServeError> {
    let listener = TcpListener::bind(options.bind)
        .await
        .map_err(|source| ServeError::Bind {
            addr: options.bind,
            source,
        })?;
    let addr = listener.local_addr().map_err(ServeError::LocalAddr)?;
    let base_url = Url::parse(&format!("http://{addr}/"))?;

    let state = Arc::new(AppState::new(
        base_url.clone(),
        options.storage_dir,
        options.extra_step,
        options.access_ttl,
        options.session_ttl,
        options.testers,
        options.ref_key_ttl,
    ));
    let app = router(state);

    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        let served = axum::serve(listener, app).with_graceful_shutdown(async move {
            // A dropped sender stops the server too.
            let _ = stopped.await;
        });
        if let Err(e) = served.await {
            tracing::error!("demo backend stopped: {e}");
        }
    });
    Ok(RunningServer {
        base_url,
        stop: Some(stop),
        task: Some(task),
    })
}

fn router(state: Arc<AppState>) -> Router {
    let launcher_api = Router::new()
        .route("/meta", get(profiles::meta))
        .route("/auth/login", post(auth::login))
        .route("/auth/refresh", post(auth::refresh))
        .route("/auth/logout", post(auth::logout))
        .route("/account", get(auth::account))
        .route("/profiles", get(profiles::list))
        .route("/sessions", post(sessions::create))
        .route("/sessions/{id}/extend", post(sessions::extend))
        .route("/sessions/{id}", delete(sessions::delete))
        .layer(middleware::from_fn(auth::require_spec_version));
    // Called by authlib, which sends no spec header.
    let yggdrasil_api = Router::new()
        .route("/yggdrasil", get(yggdrasil::metadata))
        .route("/yggdrasil/", get(yggdrasil::metadata))
        .route(
            "/yggdrasil/sessionserver/session/minecraft/join",
            post(yggdrasil::join),
        )
        .route(
            "/yggdrasil/sessionserver/session/minecraft/hasJoined",
            get(yggdrasil::has_joined),
        )
        .route(
            "/yggdrasil/sessionserver/session/minecraft/profile/{uuid}",
            get(yggdrasil::profile),
        )
        .route(
            "/yggdrasil/api/profiles/minecraft",
            post(yggdrasil::profiles_by_name),
        );
    Router::new()
        .merge(launcher_api)
        .merge(yggdrasil_api)
        // Opened by the player in a browser, so no spec header.
        .route("/demo/external/{flow}", get(auth::confirm_external))
        .nest_service("/storage", ServeDir::new(&state.storage_dir))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            storage::guard_test_refs,
        ))
        .with_state(state)
}

/// A launcher API failure in the one `Error` format.
#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code::INVALID_REQUEST, message)
    }

    fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, code::UNAUTHORIZED, message)
    }

    fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, code::FORBIDDEN, message)
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, code::NOT_FOUND, message)
    }

    /// Logs the cause; the player only gets a generic message.
    fn internal(cause: impl std::fmt::Display) -> Self {
        tracing::error!("demo backend failure: {cause}");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            code::INTERNAL,
            "The backend failed. Try again later.",
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(ErrorBody::new(self.code, self.message))).into_response()
    }
}
