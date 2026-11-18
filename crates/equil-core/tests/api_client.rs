// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::collections::BTreeMap;

use axum::Json;
use axum::Router;
use axum::routing::get;
use equil_api::Secret;
use equil_api::client::{ApiClient, ClientError};
use equil_api::wire::{Account, FieldKind, LoginRequest, LoginResponse, StepKind, Tokens};
use equil_publisher::serve::ExtraStep;
use serde_json::json;
use support::{FixtureRepo, publish_fixture, signing_key, start_backend};
use tempfile::TempDir;
use url::Url;

fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// Runs the credentials step and any further steps, answering the `code`
/// field of a form with `123456`.
async fn log_in(client: &ApiClient, username: &str) -> (Tokens, Account) {
    let first = client
        .login(&LoginRequest {
            flow: None,
            values: BTreeMap::new(),
        })
        .await
        .unwrap();
    let LoginResponse::Step { flow, step } = first else {
        panic!("the first call must return a step");
    };
    assert_eq!(step.kind, StepKind::Form);
    let ids: Vec<_> = step.fields.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["username", "password"]);

    let second = client
        .login(&LoginRequest {
            flow: Some(flow),
            values: values(&[("username", username), ("password", "secret")]),
        })
        .await
        .unwrap();
    match second {
        LoginResponse::Done { tokens, account } => (tokens, account),
        other => panic!("expected done, got {other:?}"),
    }
}

async fn published() -> TempDir {
    let repo = FixtureRepo::new();
    publish_fixture(&repo).await.0
}

#[tokio::test]
async fn meta_of_a_published_storage() {
    let repo = FixtureRepo::new();
    let (storage, _) = publish_fixture(&repo).await;
    let (server, client) = start_backend(&storage, |_| {}).await;

    let meta = client.meta().await.unwrap();
    assert_eq!(meta.spec_version, 1);
    assert_eq!(meta.project.name, "equilauncher demo");
    assert_eq!(meta.storage, [server.base_url.join("storage/").unwrap()]);
    assert_eq!(
        meta.public_key,
        Some(signing_key().public_key().to_string())
    );
}

#[tokio::test]
async fn the_base_url_is_normalized() {
    let storage = published().await;
    let (server, _) = start_backend(&storage, |_| {}).await;
    let mut bare = server.base_url.clone();
    bare.set_path("");
    let client = ApiClient::new(bare).unwrap();
    assert!(client.base_url().path().ends_with('/'));
    client.meta().await.unwrap();

    let nested = Url::parse("http://127.0.0.1:1/api/v1").unwrap();
    assert_eq!(
        ApiClient::new(nested).unwrap().base_url().as_str(),
        "http://127.0.0.1:1/api/v1/"
    );
    assert!(ApiClient::new(Url::parse("mailto:a@b.c").unwrap()).is_err());
}

#[tokio::test]
async fn login_account_and_profiles() {
    let storage = published().await;
    let (_server, client) = start_backend(&storage, |_| {}).await;

    let (tokens, account) = log_in(&client, "Steve").await;
    assert_eq!(account.username, "Steve");
    assert_eq!(client.account(&tokens.access_token).await.unwrap(), account);

    let profiles = client.profiles(&tokens.access_token).await.unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].id, "main");
}

#[tokio::test]
async fn login_with_an_extra_form_step() {
    let storage = published().await;
    let (_server, client) = start_backend(&storage, |o| o.extra_step = Some(ExtraStep::Form)).await;

    let LoginResponse::Step { flow, .. } = client
        .login(&LoginRequest {
            flow: None,
            values: BTreeMap::new(),
        })
        .await
        .unwrap()
    else {
        panic!("expected a step");
    };
    let LoginResponse::Step { flow: same, step } = client
        .login(&LoginRequest {
            flow: Some(flow.clone()),
            values: values(&[("username", "Alex"), ("password", "x")]),
        })
        .await
        .unwrap()
    else {
        panic!("expected the extra step");
    };
    assert_eq!(same, flow);
    assert_eq!(step.kind, StepKind::Form);
    assert_eq!(step.fields[0].id, "code");
    assert_eq!(step.fields[0].kind, FieldKind::Code);

    // A step answered wrongly is an API error with the backend's message.
    let error = client
        .login(&LoginRequest {
            flow: Some(flow.clone()),
            values: BTreeMap::new(),
        })
        .await
        .unwrap_err();
    let ClientError::Api { status, code, .. } = &error else {
        panic!("expected an API error, got {error:?}");
    };
    assert_eq!((*status, code.as_str()), (400, "invalid_request"));

    let LoginResponse::Done { account, .. } = client
        .login(&LoginRequest {
            flow: Some(flow),
            values: values(&[("code", "123456")]),
        })
        .await
        .unwrap()
    else {
        panic!("expected done");
    };
    assert_eq!(account.username, "Alex");
}

#[tokio::test]
async fn refresh_issues_new_tokens() {
    let storage = published().await;
    let (_server, client) = start_backend(&storage, |_| {}).await;
    let (tokens, account) = log_in(&client, "Steve").await;

    let fresh = client.refresh(&tokens.refresh_token).await.unwrap();
    assert_ne!(fresh.access_token, tokens.access_token);
    assert_eq!(client.account(&fresh.access_token).await.unwrap(), account);

    let bad = client.refresh(&Secret::new("nope")).await.unwrap_err();
    assert!(
        matches!(bad, ClientError::Api { status: 403, .. }),
        "{bad:?}"
    );
}

#[tokio::test]
async fn sessions_are_created_extended_and_revoked() {
    let storage = published().await;
    let (server, client) = start_backend(&storage, |_| {}).await;
    let (tokens, _) = log_in(&client, "Steve").await;
    let access = &tokens.access_token;

    let session = client.create_session(access, "main").await.unwrap();
    assert!(session.id.starts_with("s-"));
    assert_eq!(session.expires_in, 300);
    assert_eq!(
        session.values.get("auth_url").map(String::as_str),
        Some(server.base_url.join("yggdrasil").unwrap().as_str())
    );

    let extended = client.extend_session(access, &session.id).await.unwrap();
    assert_eq!(extended.expires_in, 300);

    client.revoke_session(access, &session.id).await.unwrap();
    let error = client
        .revoke_session(access, &session.id)
        .await
        .unwrap_err();
    let ClientError::Api {
        status,
        code,
        message,
    } = &error
    else {
        panic!("expected an API error, got {error:?}");
    };
    assert_eq!((*status, code.as_str()), (404, "not_found"));
    assert_eq!(message, "Unknown game session.");
    assert_eq!(error.to_string(), "Unknown game session.");
    assert!(!error.is_unauthorized());

    let unknown = client.create_session(access, "missing").await.unwrap_err();
    assert!(matches!(unknown, ClientError::Api { status: 404, .. }));
}

#[tokio::test]
async fn after_logout_the_access_token_is_unauthorized() {
    let storage = published().await;
    let (_server, client) = start_backend(&storage, |_| {}).await;
    let (tokens, _) = log_in(&client, "Steve").await;

    client
        .logout(&tokens.access_token, &tokens.refresh_token)
        .await
        .unwrap();
    let error = client.account(&tokens.access_token).await.unwrap_err();
    assert!(error.is_unauthorized(), "{error:?}");
    let error = client.profiles(&Secret::new("garbage")).await.unwrap_err();
    assert!(error.is_unauthorized(), "{error:?}");
}

#[tokio::test]
async fn an_unreachable_backend_is_a_network_error() {
    let storage = published().await;
    let (server, client) = start_backend(&storage, |_| {}).await;
    server.shutdown().await;
    let error = client.meta().await.unwrap_err();
    assert!(matches!(error, ClientError::Network(_)), "{error:?}");
}

/// A stub backend whose `/meta` answers `body`; `status` is its HTTP status.
async fn stub(status: u16, body: serde_json::Value) -> ApiClient {
    let status = axum::http::StatusCode::from_u16(status).unwrap();
    let app = Router::new().route("/meta", get(move || async move { (status, Json(body)) }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    ApiClient::new(url).unwrap()
}

#[tokio::test]
async fn another_spec_version_is_a_mismatch() {
    let client = stub(
        200,
        json!({"spec_version": 2, "project": {"name": "Other"}, "storage": []}),
    )
    .await;
    let error = client.meta().await.unwrap_err();
    assert!(
        matches!(
            error,
            ClientError::SpecMismatch {
                backend: 2,
                launcher: 1
            }
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn unreadable_and_foreign_answers() {
    let client = stub(200, json!({"hello": "world"})).await;
    assert!(matches!(
        client.meta().await.unwrap_err(),
        ClientError::Decode(_)
    ));

    // An error without the launcher API body keeps only the status.
    let client = stub(503, json!({"oops": true})).await;
    assert!(matches!(
        client.meta().await.unwrap_err(),
        ClientError::Status { status: 503 }
    ));
}
