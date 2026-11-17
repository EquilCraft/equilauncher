// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use equi_api::wire::{
    Account, ErrorBody, LoginResponse, Meta, ProfileList, Step, StepKind, Tokens,
};
use equi_api::{SPEC_VERSION_HEADER, Secret};
use equi_format::manifest::Manifest;
use equi_format::sign::PublicKey;
use equi_format::signed_ref::SignedRef;
use equi_format::storage::object_key;
use equi_publisher::serve::{ExtraStep, RunningServer, ServeOptions, spawn};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};
use support::{Fixture, key};
use url::Url;

struct Backend {
    server: RunningServer,
    client: Client,
}

async fn start(storage_dir: std::path::PathBuf, extra_step: Option<ExtraStep>) -> Backend {
    start_with(storage_dir, extra_step, Duration::from_secs(900)).await
}

async fn start_with(
    storage_dir: std::path::PathBuf,
    extra_step: Option<ExtraStep>,
    access_ttl: Duration,
) -> Backend {
    let server = spawn(ServeOptions {
        storage_dir,
        bind: "127.0.0.1:0".parse().unwrap(),
        extra_step,
        access_ttl,
        session_ttl: Duration::from_secs(300),
    })
    .await
    .unwrap();
    Backend {
        server,
        client: Client::new(),
    }
}

impl Backend {
    fn url(&self, path: &str) -> Url {
        self.server.base_url.join(path).unwrap()
    }

    /// A launcher request with the spec header.
    fn req(&self, method: Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, self.url(path))
            .header(SPEC_VERSION_HEADER, "1")
    }

    async fn login_call(&self, flow: Option<&str>, values: Value) -> Response {
        let mut body = json!({ "values": values });
        if let Some(flow) = flow {
            body["flow"] = json!(flow);
        }
        self.req(Method::POST, "auth/login")
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn login_step(&self, flow: Option<&str>, values: Value) -> LoginResponse {
        let response = self.login_call(flow, values).await;
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }

    /// Runs the first two calls: the form, then the credentials.
    async fn start_login(&self, username: &str) -> LoginResponse {
        let LoginResponse::Step { flow, .. } = self.login_step(None, json!({})).await else {
            panic!("the first call must return a step");
        };
        self.login_step(
            Some(&flow),
            json!({"username": username, "password": "anything"}),
        )
        .await
    }

    async fn login(&self, username: &str) -> (Tokens, Account) {
        match self.start_login(username).await {
            LoginResponse::Done { tokens, account } => (tokens, account),
            other => panic!("expected done, got {other:?}"),
        }
    }

    fn authed(&self, method: Method, path: &str, token: &Secret) -> RequestBuilder {
        self.req(method, path).bearer_auth(token.expose())
    }
}

async fn error_of(response: Response, status: StatusCode) -> equi_api::wire::ErrorDetail {
    assert_eq!(response.status(), status);
    response.json::<ErrorBody>().await.unwrap().error
}

fn step_of(response: LoginResponse) -> (String, Step) {
    match response {
        LoginResponse::Step { flow, step } => (flow, step),
        other => panic!("expected a step, got {other:?}"),
    }
}

#[tokio::test]
async fn meta_of_a_published_storage() {
    let fx = Fixture::new();
    fx.publish().await;
    let backend = start(fx.storage.clone(), None).await;

    let response = backend.req(Method::GET, "meta").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let meta: Meta = response.json().await.unwrap();
    assert_eq!(meta.spec_version, 1);
    assert_eq!(meta.project.name, "equilauncher demo");
    assert_eq!(meta.storage, [backend.url("storage/")]);
    assert_eq!(meta.public_key, Some(key().public_key().to_string()));
    assert!(meta.launcher.is_none());
}

#[tokio::test]
async fn meta_without_profiles_has_no_key() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let meta: Meta = backend
        .req(Method::GET, "meta")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta.public_key, None);
}

#[tokio::test]
async fn a_missing_or_wrong_spec_header_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;

    for path in ["meta", "profiles", "account"] {
        let response = backend.client.get(backend.url(path)).send().await.unwrap();
        let error = error_of(response, StatusCode::BAD_REQUEST).await;
        assert_eq!(error.code, "spec_version_mismatch", "{path}");
    }
    let response = backend
        .client
        .post(backend.url("auth/login"))
        .header(SPEC_VERSION_HEADER, "2")
        .json(&json!({"values": {}}))
        .send()
        .await
        .unwrap();
    let error = error_of(response, StatusCode::BAD_REQUEST).await;
    assert_eq!(error.code, "spec_version_mismatch");
    assert!(
        error.message.contains("spec version 1"),
        "{}",
        error.message
    );
}

#[tokio::test]
async fn login_without_an_extra_step() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;

    let (flow, step) = step_of(backend.login_step(None, json!({})).await);
    assert_eq!(step.kind, StepKind::Form);
    let fields: Vec<_> = step
        .fields
        .iter()
        .map(|f| (f.id.as_str(), f.kind))
        .collect();
    assert_eq!(
        fields,
        [
            ("username", equi_api::wire::FieldKind::Text),
            ("password", equi_api::wire::FieldKind::Password)
        ]
    );

    let done = backend
        .login_step(
            Some(&flow),
            json!({"username": "Steve", "password": "hunter2"}),
        )
        .await;
    let LoginResponse::Done { tokens, account } = done else {
        panic!("expected done");
    };
    assert_eq!(account.username, "Steve");
    assert_eq!(account.uuid.get_version_num(), 4);
    assert_eq!(tokens.expires_in, 900);
    assert_ne!(tokens.access_token, tokens.refresh_token);

    // The flow is spent.
    let response = backend
        .login_call(Some(&flow), json!({"username": "Steve"}))
        .await;
    assert_eq!(
        error_of(response, StatusCode::BAD_REQUEST).await.code,
        "invalid_request"
    );
}

#[tokio::test]
async fn uuids_are_stable_per_username_and_tokens_are_random() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let (first_tokens, first) = backend.login("Steve").await;
    let (second_tokens, second) = backend.login("Steve").await;
    let (_, other) = backend.login("Alex").await;
    assert_eq!(first.uuid, second.uuid);
    assert_ne!(first.uuid, other.uuid);
    assert_ne!(first_tokens.access_token, second_tokens.access_token);
    assert_ne!(first_tokens.refresh_token, second_tokens.refresh_token);
}

#[tokio::test]
async fn an_empty_username_is_invalid() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let (flow, _) = step_of(backend.login_step(None, json!({})).await);

    for values in [json!({}), json!({"username": "  ", "password": "x"})] {
        let response = backend.login_call(Some(&flow), values).await;
        assert_eq!(
            error_of(response, StatusCode::BAD_REQUEST).await.code,
            "invalid_request"
        );
    }
    // The flow survives a refused attempt.
    let LoginResponse::Done { .. } = backend
        .login_step(Some(&flow), json!({"username": "Steve", "password": ""}))
        .await
    else {
        panic!("expected done");
    };

    let response = backend.login_call(Some("f-unknown"), json!({})).await;
    assert_eq!(
        error_of(response, StatusCode::BAD_REQUEST).await.code,
        "invalid_request"
    );
    let response = backend
        .req(Method::POST, "auth/login")
        .body("not json")
        .send()
        .await
        .unwrap();
    assert_eq!(
        error_of(response, StatusCode::BAD_REQUEST).await.code,
        "invalid_request"
    );
}

#[tokio::test]
async fn the_form_extra_step() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), Some(ExtraStep::Form)).await;

    let (flow, step) = step_of(backend.start_login("Steve").await);
    assert_eq!(step.kind, StepKind::Form);
    assert_eq!(step.fields.len(), 1);
    assert_eq!(step.fields[0].id, "code");
    assert_eq!(step.fields[0].kind, equi_api::wire::FieldKind::Code);

    let response = backend.login_call(Some(&flow), json!({})).await;
    assert_eq!(
        error_of(response, StatusCode::BAD_REQUEST).await.code,
        "invalid_request"
    );
    let LoginResponse::Done { account, .. } = backend
        .login_step(Some(&flow), json!({"code": "123456"}))
        .await
    else {
        panic!("expected done");
    };
    assert_eq!(account.username, "Steve");
}

#[tokio::test]
async fn the_image_extra_step() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), Some(ExtraStep::Image)).await;

    let (flow, step) = step_of(backend.start_login("Steve").await);
    assert_eq!(step.kind, StepKind::Image);
    assert_eq!(step.fields[0].id, "answer");
    let image = step.image.unwrap();
    assert_eq!(image.media_type, "image/png");
    // The PNG signature in base64.
    assert!(image.data.starts_with("iVBORw0KGgo"), "{}", image.data);

    let response = backend.login_call(Some(&flow), json!({"code": "x"})).await;
    assert_eq!(
        error_of(response, StatusCode::BAD_REQUEST).await.code,
        "invalid_request"
    );
    let LoginResponse::Done { .. } = backend
        .login_step(Some(&flow), json!({"answer": "42"}))
        .await
    else {
        panic!("expected done");
    };
}

#[tokio::test]
async fn the_external_extra_step() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), Some(ExtraStep::External)).await;

    let (flow, step) = step_of(backend.start_login("Steve").await);
    assert_eq!(step.kind, StepKind::External);
    assert_eq!(step.poll_interval, Some(1.0));
    let url = step.url.unwrap();
    assert_eq!(url, backend.url(&format!("demo/external/{flow}")));

    // Pending: the same step, the same flow.
    let (pending_flow, pending) = step_of(backend.login_step(Some(&flow), json!({})).await);
    assert_eq!(pending_flow, flow);
    assert_eq!(pending.kind, StepKind::External);
    assert_eq!(pending.url, Some(url.clone()));

    // The player opens the link in a browser: no spec header.
    let response = backend.client.get(url).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let LoginResponse::Done { account, .. } = backend.login_step(Some(&flow), json!({})).await
    else {
        panic!("expected done after the confirmation");
    };
    assert_eq!(account.username, "Steve");

    // An unknown flow cannot be confirmed.
    let response = backend
        .client
        .get(backend.url("demo/external/f-nope"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn refresh_rotates_the_refresh_token() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let (tokens, account) = backend.login("Steve").await;

    let response = backend
        .req(Method::POST, "auth/refresh")
        .json(&json!({"refresh_token": tokens.refresh_token.expose()}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let fresh: Tokens = response.json().await.unwrap();
    assert_ne!(fresh.refresh_token, tokens.refresh_token);
    assert_ne!(fresh.access_token, tokens.access_token);
    assert_eq!(fresh.expires_in, 900);

    // The new access token works and belongs to the same account.
    let again: Account = backend
        .authed(Method::GET, "account", &fresh.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(again, account);

    // The old refresh token is rejected, and so is an unknown one.
    for stale in [tokens.refresh_token.expose(), "r-unknown"] {
        let response = backend
            .req(Method::POST, "auth/refresh")
            .json(&json!({"refresh_token": stale}))
            .send()
            .await
            .unwrap();
        assert_eq!(
            error_of(response, StatusCode::FORBIDDEN).await.code,
            "forbidden"
        );
    }
}

#[tokio::test]
async fn account_needs_a_valid_token() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let (tokens, account) = backend.login("Steve").await;

    let response = backend
        .authed(Method::GET, "account", &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.json::<Account>().await.unwrap(), account);

    for request in [
        backend.req(Method::GET, "account"),
        backend.req(Method::GET, "account").bearer_auth("garbage"),
        // A refresh token is not an access token.
        backend
            .req(Method::GET, "account")
            .bearer_auth(tokens.refresh_token.expose()),
    ] {
        let error = error_of(request.send().await.unwrap(), StatusCode::UNAUTHORIZED).await;
        assert_eq!(error.code, "unauthorized");
    }
}

#[tokio::test]
async fn an_expired_access_token_is_unauthorized() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start_with(dir.path().to_owned(), None, Duration::from_millis(100)).await;
    let (tokens, _) = backend.login("Steve").await;
    assert_eq!(tokens.expires_in, 0);

    tokio::time::sleep(Duration::from_millis(250)).await;
    let response = backend
        .authed(Method::GET, "account", &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(
        error_of(response, StatusCode::UNAUTHORIZED).await.code,
        "unauthorized"
    );
    // The refresh token still works.
    let response = backend
        .req(Method::POST, "auth/refresh")
        .json(&json!({"refresh_token": tokens.refresh_token.expose()}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn profiles_point_at_storage_that_opens_with_the_key() {
    let fx = Fixture::new();
    fx.publish().await;
    let backend = start(fx.storage.clone(), None).await;
    let (tokens, _) = backend.login("Steve").await;

    let response = backend
        .authed(Method::GET, "profiles", &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let list: ProfileList = response.json().await.unwrap();
    let ids: Vec<_> = list
        .profiles
        .iter()
        .map(|p| (p.id.as_str(), p.name.as_str()))
        .collect();
    assert_eq!(ids, [("alpha", "alpha"), ("beta", "beta")]);

    let meta: Meta = backend
        .req(Method::GET, "meta")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let trusted: PublicKey = meta.public_key.unwrap().parse().unwrap();

    for profile in &list.profiles {
        assert_eq!(
            profile.manifest_url,
            backend.url(&format!("storage/profiles/{}/current.json", profile.id))
        );
        // Storage needs neither the spec header nor a token.
        let ref_bytes = backend
            .client
            .get(profile.manifest_url.clone())
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        let signed = SignedRef::from_json(&ref_bytes).unwrap();
        let object = backend.url(&format!("storage/{}", object_key(&signed.hash)));
        let manifest_bytes = backend
            .client
            .get(object)
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        signed.open(&manifest_bytes, &[trusted]).unwrap();
        let manifest = Manifest::from_json(&manifest_bytes).unwrap();
        assert_eq!(manifest.profile.as_str(), profile.id);
    }
}

#[tokio::test]
async fn profiles_are_read_on_every_request() {
    let fx = Fixture::new();
    std::fs::create_dir_all(&fx.storage).unwrap();
    let backend = start(fx.storage.clone(), None).await;
    let (tokens, _) = backend.login("Steve").await;

    let list = |backend: &Backend| {
        backend
            .authed(Method::GET, "profiles", &tokens.access_token)
            .send()
    };
    let empty: ProfileList = list(&backend).await.unwrap().json().await.unwrap();
    assert!(empty.profiles.is_empty());

    fx.publish().await;
    let filled: ProfileList = list(&backend).await.unwrap().json().await.unwrap();
    assert_eq!(filled.profiles.len(), 2);
    let meta: Meta = backend
        .req(Method::GET, "meta")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(meta.public_key.is_some());
}

#[tokio::test]
async fn profiles_need_a_token() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let response = backend.req(Method::GET, "profiles").send().await.unwrap();
    assert_eq!(
        error_of(response, StatusCode::UNAUTHORIZED).await.code,
        "unauthorized"
    );
}

#[tokio::test]
async fn logout_kills_both_tokens() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let (tokens, _) = backend.login("Steve").await;
    let (other, _) = backend.login("Alex").await;

    let response = backend
        .authed(Method::POST, "auth/logout", &tokens.access_token)
        .json(&json!({"refresh_token": tokens.refresh_token.expose()}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = backend
        .authed(Method::GET, "account", &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(
        error_of(response, StatusCode::UNAUTHORIZED).await.code,
        "unauthorized"
    );
    let response = backend
        .req(Method::POST, "auth/refresh")
        .json(&json!({"refresh_token": tokens.refresh_token.expose()}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        error_of(response, StatusCode::FORBIDDEN).await.code,
        "forbidden"
    );

    // Another account is not affected.
    let response = backend
        .authed(Method::GET, "account", &other.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Logout itself needs a valid access token.
    let response = backend
        .req(Method::POST, "auth/logout")
        .json(&json!({"refresh_token": other.refresh_token.expose()}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        error_of(response, StatusCode::UNAUTHORIZED).await.code,
        "unauthorized"
    );
}

#[tokio::test]
async fn logout_after_a_refresh_kills_the_rotated_pair() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let (tokens, _) = backend.login("Steve").await;
    let fresh: Tokens = backend
        .req(Method::POST, "auth/refresh")
        .json(&json!({"refresh_token": tokens.refresh_token.expose()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let response = backend
        .authed(Method::POST, "auth/logout", &fresh.access_token)
        .json(&json!({"refresh_token": fresh.refresh_token.expose()}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    // The access token issued before the rotation is dead as well.
    let response = backend
        .authed(Method::GET, "account", &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn shutdown_stops_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let meta_url = backend.url("meta");
    let client = backend.client.clone();
    backend.server.shutdown().await;
    assert!(
        client
            .get(meta_url)
            .header(SPEC_VERSION_HEADER, "1")
            .send()
            .await
            .is_err()
    );
}

/// Kills the child process when the test ends, also on a failed assertion.
struct KillOnDrop(Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn the_cli_serves_and_warns() {
    let fx = Fixture::new();
    fx.publish().await;
    let mut child = KillOnDrop(
        Command::new(env!("CARGO_BIN_EXE_equi-publisher"))
            .args(["serve", "--memory", "--bind", "127.0.0.1:0", "--storage"])
            .arg(&fx.storage)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut stderr = BufReader::new(child.0.stderr.take().unwrap());
    let mut warning = String::new();
    stderr.read_line(&mut warning).unwrap();
    assert_eq!(
        warning.trim_end(),
        "demo backend: accepts any password, not for production"
    );
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    let url: Url = line
        .trim_end()
        .strip_prefix("listening on ")
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(url.host_str(), Some("127.0.0.1"));

    let meta: Meta = Client::new()
        .get(url.join("meta").unwrap())
        .header(SPEC_VERSION_HEADER, "1")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta.spec_version, 1);
    assert!(meta.public_key.is_some());
}

#[test]
fn the_cli_requires_memory() {
    let output = Command::new(env!("CARGO_BIN_EXE_equi-publisher"))
        .args(["serve", "--storage", "."])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--memory"));
}
