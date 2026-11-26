// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use equil_api::SPEC_VERSION_HEADER;
use equil_api::wire::{
    Account, CreateSession, ExtendedSession, GameSession, LoginResponse, Meta, ProfileList, Step,
    StepKind, Tokens,
};
use equil_format::manifest::Manifest;
use equil_format::platform::{Arch, Os, Platform};
use equil_format::release::{ArtifactKind, ReleaseManifest};
use equil_format::sign::PublicKey;
use equil_format::signed_ref::SignedRef;
use equil_format::storage::object_key;
use equil_publisher::publish::{ArtifactSpec, ReleaseOptions, publish_release};
use equil_publisher::serve::ExtraStep;
use object_store::ObjectStore;
use object_store::local::LocalFileSystem;
use reqwest::{Client, Method, Response, StatusCode};
use serde_json::json;
use support::backend::{Backend, error_of, start, start_testers, start_with};
use support::{Fixture, key};
use url::Url;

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

fn release_options(dir: &std::path::Path, build: i64) -> ReleaseOptions {
    let path = dir.join("launcher");
    std::fs::write(&path, b"launcher bytes").unwrap();
    ReleaseOptions {
        build,
        artifacts: vec![ArtifactSpec {
            kind: ArtifactKind::Launcher,
            platform: Platform::new(Os::Linux, Arch::X86_64),
            path,
        }],
        signing_key: key(),
    }
}

async fn get_meta(backend: &Backend) -> Response {
    backend.req(Method::GET, "meta").send().await.unwrap()
}

#[tokio::test]
async fn meta_announces_the_published_release() {
    let dir = tempfile::tempdir().unwrap();
    let storage = dir.path().join("storage");
    std::fs::create_dir_all(&storage).unwrap();
    let store: Arc<dyn ObjectStore> = Arc::new(LocalFileSystem::new_with_prefix(&storage).unwrap());
    let backend = start(storage.clone(), None).await;

    // Read on every request: nothing, then build 42, then build 43.
    let meta: Meta = get_meta(&backend).await.json().await.unwrap();
    assert!(meta.launcher.is_none());

    publish_release(store.clone(), &release_options(dir.path(), 42))
        .await
        .unwrap();
    let meta: Meta = get_meta(&backend).await.json().await.unwrap();
    let launcher = meta.launcher.unwrap();
    assert_eq!(launcher.required_build, 42);
    assert_eq!(
        launcher.release_url,
        backend.url("storage/launcher/current.json")
    );

    // The URL serves the ref, which opens with the key.
    let bytes = backend
        .client
        .get(launcher.release_url.clone())
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let signed = SignedRef::from_json(&bytes).unwrap();
    let manifest_bytes = backend
        .client
        .get(backend.url(&format!("storage/{}", object_key(&signed.hash))))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let release = ReleaseManifest::open(&signed, &manifest_bytes, &[key().public_key()]).unwrap();
    assert_eq!(release.build, 42);

    publish_release(store, &release_options(dir.path(), 43))
        .await
        .unwrap();
    let meta: Meta = get_meta(&backend).await.json().await.unwrap();
    assert_eq!(meta.launcher.unwrap().required_build, 43);
}

#[tokio::test]
async fn an_unreadable_release_ref_is_a_500() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("launcher")).unwrap();
    std::fs::write(dir.path().join("launcher/current.json"), b"garbage").unwrap();
    let backend = start(dir.path().to_owned(), None).await;
    let response = get_meta(&backend).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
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
            ("username", equil_api::wire::FieldKind::Text),
            ("password", equil_api::wire::FieldKind::Password)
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
async fn a_username_has_the_same_uuid_in_every_serve_process() {
    let dir = tempfile::tempdir().unwrap();
    let first = start(dir.path().to_owned(), None).await;
    let second = start(dir.path().to_owned(), None).await;
    let (_, alex) = first.login("alex").await;
    let (_, again) = second.login("alex").await;
    let (_, steve) = first.login("steve").await;
    assert_eq!(alex.uuid, again.uuid);
    assert_ne!(alex.uuid, steve.uuid);
    // Usernames are case-sensitive, as the user map is.
    let (_, upper) = first.login("Alex").await;
    assert_ne!(alex.uuid, upper.uuid);
    assert_eq!(alex.uuid.get_version_num(), 4);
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
    assert_eq!(step.fields[0].kind, equil_api::wire::FieldKind::Code);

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

#[test]
fn the_demo_offers_only_form_and_external_extra_steps() {
    use clap::ValueEnum;

    assert_eq!(
        ExtraStep::value_variants(),
        [ExtraStep::Form, ExtraStep::External]
    );
    assert!(ExtraStep::from_str("image", true).is_err());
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
    let backend = start_with(
        dir.path().to_owned(),
        None,
        Duration::from_millis(100),
        Duration::from_secs(300),
    )
    .await;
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

/// Writes a profile's ref and manifest object by hand, as a publication would.
fn store_manifest(storage: &std::path::Path, manifest: &Manifest, write_object: bool) {
    let bytes = manifest.to_json();
    let signed = SignedRef::create(&bytes, &key());
    let ref_path = storage.join(format!("profiles/{}/current.json", manifest.profile));
    std::fs::create_dir_all(ref_path.parent().unwrap()).unwrap();
    std::fs::write(ref_path, signed.to_json()).unwrap();
    if write_object {
        let object = storage.join(object_key(&signed.hash));
        std::fs::create_dir_all(object.parent().unwrap()).unwrap();
        std::fs::write(object, bytes).unwrap();
    }
}

#[tokio::test]
async fn profiles_carry_the_version_of_their_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let launch = |id: &str, version: Option<&str>| {
        let profile =
            equil_format::profile::ProfileFile::from_toml("main_class = \"M\"\n").unwrap();
        let mut manifest = Manifest::new(support::profile_id(id), 1, profile.launch());
        manifest.minecraft_version = version.map(str::to_owned);
        manifest
    };
    store_manifest(dir.path(), &launch("modern", Some("1.20.1")), true);
    store_manifest(dir.path(), &launch("plain", None), true);
    // The object is missing: no version, but the list still works.
    store_manifest(dir.path(), &launch("lost", Some("1.8")), false);

    let backend = start(dir.path().to_owned(), None).await;
    let (tokens, _) = backend.login("Steve").await;
    let list: ProfileList = backend
        .authed(Method::GET, "profiles", &tokens.access_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let versions: Vec<_> = list
        .profiles
        .iter()
        .map(|p| (p.id.as_str(), p.version.as_deref()))
        .collect();
    assert_eq!(
        versions,
        [("lost", None), ("modern", Some("1.20.1")), ("plain", None)]
    );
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

impl Backend {
    async fn create_session(&self, token: &Tokens, profile_id: &str) -> Response {
        self.authed(Method::POST, "sessions", &token.access_token)
            .json(&CreateSession {
                profile_id: profile_id.to_owned(),
            })
            .send()
            .await
            .unwrap()
    }

    async fn new_session(&self, token: &Tokens, profile_id: &str) -> GameSession {
        let response = self.create_session(token, profile_id).await;
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }

    async fn extend_session(&self, token: &Tokens, id: &str) -> Response {
        self.authed(
            Method::POST,
            &format!("sessions/{id}/extend"),
            &token.access_token,
        )
        .send()
        .await
        .unwrap()
    }

    async fn delete_session(&self, token: &Tokens, id: &str) -> Response {
        self.authed(
            Method::DELETE,
            &format!("sessions/{id}"),
            &token.access_token,
        )
        .send()
        .await
        .unwrap()
    }
}

async fn published_backend(session_ttl: Duration) -> (Fixture, Backend) {
    let fx = Fixture::new();
    fx.publish().await;
    let backend = start_with(
        fx.storage.clone(),
        None,
        Duration::from_secs(900),
        session_ttl,
    )
    .await;
    (fx, backend)
}

#[tokio::test]
async fn the_scripted_flow_login_profiles_create_extend_revoke() {
    let (_fx, backend) = published_backend(Duration::from_secs(300)).await;
    let (tokens, _) = backend.login("Steve").await;

    let response = backend
        .authed(Method::GET, "profiles", &tokens.access_token)
        .send()
        .await
        .unwrap();
    let profiles: ProfileList = response.json().await.unwrap();
    let profile_id = profiles.profiles[0].id.clone();

    let session = backend.new_session(&tokens, &profile_id).await;
    assert_eq!(session.expires_in, 300);
    assert_eq!(session.extend_interval, 100);
    assert!(!session.id.is_empty());
    assert!(!session.game_token.expose().is_empty());
    assert_eq!(
        session.values.get("auth_url").map(String::as_str),
        Some(backend.url("yggdrasil").as_str())
    );
    assert_eq!(session.values.len(), 1);

    let response = backend.extend_session(&tokens, &session.id).await;
    assert_eq!(response.status(), StatusCode::OK);
    let extended: ExtendedSession = response.json().await.unwrap();
    assert_eq!(extended.expires_in, 300);

    let response = backend.delete_session(&tokens, &session.id).await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = backend.extend_session(&tokens, &session.id).await;
    assert_eq!(
        error_of(response, StatusCode::NOT_FOUND).await.code,
        "not_found"
    );
    // Revoking twice is a 404 too.
    let response = backend.delete_session(&tokens, &session.id).await;
    assert_eq!(
        error_of(response, StatusCode::NOT_FOUND).await.code,
        "not_found"
    );
}

#[tokio::test]
async fn every_session_gets_its_own_id_and_token() {
    let (_fx, backend) = published_backend(Duration::from_secs(300)).await;
    let (tokens, _) = backend.login("Steve").await;
    let first = backend.new_session(&tokens, "alpha").await;
    let second = backend.new_session(&tokens, "beta").await;
    assert_ne!(first.id, second.id);
    assert_ne!(first.game_token, second.game_token);
    // Revoking one leaves the other alone.
    backend.delete_session(&tokens, &first.id).await;
    let response = backend.extend_session(&tokens, &second.id).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn the_extend_interval_is_a_third_of_the_ttl_and_at_least_one_second() {
    let (_fx, backend) = published_backend(Duration::from_secs(1)).await;
    let (tokens, _) = backend.login("Steve").await;
    let session = backend.new_session(&tokens, "alpha").await;
    assert_eq!((session.expires_in, session.extend_interval), (1, 1));
}

#[tokio::test]
async fn a_session_expires_unless_it_is_extended() {
    let (_fx, backend) = published_backend(Duration::from_secs(1)).await;
    let (tokens, _) = backend.login("Steve").await;

    let kept = backend.new_session(&tokens, "alpha").await;
    let lapsed = backend.new_session(&tokens, "alpha").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    // Extending resets the expiry to a full TTL from now.
    assert_eq!(
        backend.extend_session(&tokens, &kept.id).await.status(),
        StatusCode::OK
    );
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        backend.extend_session(&tokens, &kept.id).await.status(),
        StatusCode::OK
    );

    let response = backend.extend_session(&tokens, &lapsed.id).await;
    assert_eq!(
        error_of(response, StatusCode::NOT_FOUND).await.code,
        "not_found"
    );
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let response = backend.extend_session(&tokens, &kept.id).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let response = backend.delete_session(&tokens, &kept.id).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_unknown_profile_is_not_found() {
    let (_fx, backend) = published_backend(Duration::from_secs(300)).await;
    let (tokens, _) = backend.login("Steve").await;
    for id in ["nope", "../alpha", ""] {
        let response = backend.create_session(&tokens, id).await;
        let error = error_of(response, StatusCode::NOT_FOUND).await;
        assert_eq!(error.code, "not_found", "{id:?}");
    }
    // Without a body the request is malformed.
    let response = backend
        .authed(Method::POST, "sessions", &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(
        error_of(response, StatusCode::BAD_REQUEST).await.code,
        "invalid_request"
    );
}

#[tokio::test]
async fn a_session_of_another_account_is_not_found() {
    let (_fx, backend) = published_backend(Duration::from_secs(300)).await;
    let (steve, _) = backend.login("Steve").await;
    let (alex, _) = backend.login("Alex").await;
    let session = backend.new_session(&steve, "alpha").await;

    let response = backend.extend_session(&alex, &session.id).await;
    assert_eq!(
        error_of(response, StatusCode::NOT_FOUND).await.code,
        "not_found"
    );
    let response = backend.delete_session(&alex, &session.id).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    // The owner's session is untouched.
    let response = backend.extend_session(&steve, &session.id).await;
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn sessions_need_a_token_and_the_spec_header() {
    let (_fx, backend) = published_backend(Duration::from_secs(300)).await;
    for (method, path) in [
        (Method::POST, "sessions"),
        (Method::POST, "sessions/s-1/extend"),
        (Method::DELETE, "sessions/s-1"),
    ] {
        let response = backend.req(method.clone(), path).send().await.unwrap();
        assert_eq!(
            error_of(response, StatusCode::UNAUTHORIZED).await.code,
            "unauthorized",
            "{path}"
        );
        let response = backend
            .client
            .request(method, backend.url(path))
            .send()
            .await
            .unwrap();
        assert_eq!(
            error_of(response, StatusCode::BAD_REQUEST).await.code,
            "spec_version_mismatch",
            "{path}"
        );
    }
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
        Command::new(env!("CARGO_BIN_EXE_equil-publisher"))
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
    let output = Command::new(env!("CARGO_BIN_EXE_equil-publisher"))
        .args(["serve", "--storage", "."])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("--memory"));
}

#[test]
fn the_cli_help_names_the_yggdrasil_limits() {
    let output = Command::new(env!("CARGO_BIN_EXE_equil-publisher"))
        .args(["serve", "--help"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let help = String::from_utf8_lossy(&output.stdout);
    assert!(help.contains("enforce-secure-profile=false"), "{help}");
    assert!(help.contains("certificates"), "{help}");
}

/// `alpha` stays public; `beta` and `gamma` are test profiles.
async fn test_fixture() -> Fixture {
    let fx = Fixture::new();
    let toml = std::fs::read_to_string(fx.path("beta/profile.toml")).unwrap();
    for id in ["beta", "gamma"] {
        fx.write(
            &format!("{id}/profile.toml"),
            format!("test = true\n{toml}").as_bytes(),
        );
        fx.write(&format!("{id}/client/libraries/lib.jar"), b"library");
    }
    fx.publish().await;
    fx
}

async fn list_of(backend: &Backend, username: &str) -> Vec<equil_api::wire::ProfileInfo> {
    let (tokens, _) = backend.login(username).await;
    let response = backend
        .authed(Method::GET, "profiles", &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json::<ProfileList>().await.unwrap().profiles
}

fn key_of(url: &Url) -> String {
    url.query_pairs()
        .find(|(name, _)| name == "key")
        .unwrap()
        .1
        .into_owned()
}

async fn status_of(backend: &Backend, url: &str) -> StatusCode {
    backend
        .client
        .get(Url::parse(url).unwrap())
        .send()
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn test_profiles_are_listed_only_to_testers_with_a_keyed_url() {
    let fx = test_fixture().await;
    let backend = start_testers(fx.storage.clone(), &["Steve"], Duration::from_secs(300)).await;

    let alex = list_of(&backend, "Alex").await;
    let ids: Vec<_> = alex.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["alpha"]);
    assert!(!alex[0].test);

    let steve = list_of(&backend, "Steve").await;
    let ids: Vec<_> = steve.iter().map(|p| (p.id.as_str(), p.test)).collect();
    assert_eq!(ids, [("alpha", false), ("beta", true), ("gamma", true)]);
    assert_eq!(steve[0].manifest_url.query(), None);
    let beta = &steve[1];
    assert_eq!(
        beta.manifest_url.path(),
        "/storage/test/profiles/beta/current.json"
    );
    assert_eq!(beta.manifest_url.query_pairs().count(), 1);
    assert_eq!(key_of(&beta.manifest_url).len(), 64);
    // Every listing issues a new key.
    let again = list_of(&backend, "Steve").await;
    assert_ne!(key_of(&again[1].manifest_url), key_of(&beta.manifest_url));
}

#[tokio::test]
async fn a_test_ref_needs_a_live_key_of_its_own_profile() {
    let fx = test_fixture().await;
    let backend = start_testers(fx.storage.clone(), &["Steve"], Duration::from_secs(300)).await;
    let steve = list_of(&backend, "Steve").await;
    let beta = steve[1].manifest_url.clone();
    let gamma_key = key_of(&steve[2].manifest_url);
    let live = key_of(&beta);
    let at = |path: &str| backend.url(path).to_string();

    let plain = beta.path().to_owned();
    assert_eq!(
        status_of(&backend, &at(&plain)).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status_of(&backend, &at(&format!("{plain}?key=wrong"))).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status_of(&backend, &at(&format!("{plain}?key={gamma_key}"))).await,
        StatusCode::FORBIDDEN
    );
    // Encoded spellings of the same ref, with a live key.
    for encoded in [
        "/storage/test/profiles/beta/current%2Ejson",
        "/storage/%74est/profiles/beta/current.json",
        "/storage/test%2Fprofiles/beta/current.json",
        "/storage/test/profiles/%62eta/current.json",
        "/storage/TEST/profiles/beta/current.json",
        "/storage/Test/profiles/beta/current.json",
        "/STORAGE/test/profiles/beta/current.json",
    ] {
        assert_eq!(
            status_of(&backend, &at(&format!("{encoded}?key={live}"))).await,
            StatusCode::FORBIDDEN,
            "{encoded}"
        );
    }
    // Other files under test/, and a dot segment, are not reachable either.
    assert_eq!(
        status_of(&backend, &at(&format!("/storage/test/?key={live}"))).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        status_of(
            &backend,
            &at(&format!(
                "/storage/test/profiles/gamma/current.json?key={live}"
            ))
        )
        .await,
        StatusCode::FORBIDDEN
    );

    let response = backend.client.get(beta.clone()).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let signed = SignedRef::from_json(&response.bytes().await.unwrap()).unwrap();

    // Objects stay public.
    let object = at(&format!("/storage/{}", object_key(&signed.hash)));
    assert_eq!(status_of(&backend, &object).await, StatusCode::OK);
}

#[tokio::test]
async fn a_test_ref_key_expires() {
    let fx = test_fixture().await;
    let backend = start_testers(fx.storage.clone(), &["Steve"], Duration::from_secs(1)).await;
    let steve = list_of(&backend, "Steve").await;
    let beta = steve[1].manifest_url.clone();
    assert_eq!(
        backend
            .client
            .get(beta.clone())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        backend.client.get(beta).send().await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn only_testers_start_a_test_profile() {
    let fx = test_fixture().await;
    let backend = start_testers(fx.storage.clone(), &["Steve"], Duration::from_secs(300)).await;
    let (alex, _) = backend.login("Alex").await;
    let (steve, _) = backend.login("Steve").await;

    let response = backend.create_session(&alex, "beta").await;
    assert_eq!(
        error_of(response, StatusCode::FORBIDDEN).await.code,
        "forbidden"
    );
    let response = backend.create_session(&steve, "beta").await;
    assert_eq!(response.status(), StatusCode::OK);
    // A public profile is open to everyone.
    let response = backend.create_session(&alex, "alpha").await;
    assert_eq!(response.status(), StatusCode::OK);
}
