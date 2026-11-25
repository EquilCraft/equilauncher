//! A demo backend started on a free port, with helpers for launcher requests.

use std::collections::BTreeSet;
use std::time::Duration;

use equil_api::wire::{Account, ErrorBody, LoginResponse, Tokens};
use equil_api::{SPEC_VERSION_HEADER, Secret};
use equil_publisher::serve::{ExtraStep, RunningServer, ServeOptions, spawn};
use reqwest::{Client, Method, RequestBuilder, Response, StatusCode};
use serde_json::{Value, json};
use url::Url;

pub struct Backend {
    pub server: RunningServer,
    pub client: Client,
}

pub async fn start(storage_dir: std::path::PathBuf, extra_step: Option<ExtraStep>) -> Backend {
    start_with(
        storage_dir,
        extra_step,
        Duration::from_secs(900),
        Duration::from_secs(300),
    )
    .await
}

pub async fn start_with(
    storage_dir: std::path::PathBuf,
    extra_step: Option<ExtraStep>,
    access_ttl: Duration,
    session_ttl: Duration,
) -> Backend {
    start_options(ServeOptions {
        storage_dir,
        bind: "127.0.0.1:0".parse().unwrap(),
        extra_step,
        access_ttl,
        session_ttl,
        testers: BTreeSet::new(),
        ref_key_ttl: Duration::from_secs(300),
    })
    .await
}

/// A backend where `testers` may play test profiles and their ref keys live
/// `ref_key_ttl`.
pub async fn start_testers(
    storage_dir: std::path::PathBuf,
    testers: &[&str],
    ref_key_ttl: Duration,
) -> Backend {
    start_options(ServeOptions {
        storage_dir,
        bind: "127.0.0.1:0".parse().unwrap(),
        extra_step: None,
        access_ttl: Duration::from_secs(900),
        session_ttl: Duration::from_secs(300),
        testers: testers.iter().map(|name| (*name).to_owned()).collect(),
        ref_key_ttl,
    })
    .await
}

async fn start_options(options: ServeOptions) -> Backend {
    let server = spawn(options).await.unwrap();
    Backend {
        server,
        client: Client::new(),
    }
}

impl Backend {
    pub fn url(&self, path: &str) -> Url {
        self.server.base_url.join(path).unwrap()
    }

    /// A launcher request with the spec header.
    pub fn req(&self, method: Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, self.url(path))
            .header(SPEC_VERSION_HEADER, "1")
    }

    pub async fn login_call(&self, flow: Option<&str>, values: Value) -> Response {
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

    pub async fn login_step(&self, flow: Option<&str>, values: Value) -> LoginResponse {
        let response = self.login_call(flow, values).await;
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }

    /// Runs the first two calls: the form, then the credentials.
    pub async fn start_login(&self, username: &str) -> LoginResponse {
        let LoginResponse::Step { flow, .. } = self.login_step(None, json!({})).await else {
            panic!("the first call must return a step");
        };
        self.login_step(
            Some(&flow),
            json!({"username": username, "password": "anything"}),
        )
        .await
    }

    pub async fn login(&self, username: &str) -> (Tokens, Account) {
        match self.start_login(username).await {
            LoginResponse::Done { tokens, account } => (tokens, account),
            other => panic!("expected done, got {other:?}"),
        }
    }

    pub fn authed(&self, method: Method, path: &str, token: &Secret) -> RequestBuilder {
        self.req(method, path).bearer_auth(token.expose())
    }
}

pub async fn error_of(response: Response, status: StatusCode) -> equil_api::wire::ErrorDetail {
    assert_eq!(response.status(), status);
    response.json::<ErrorBody>().await.unwrap().error
}
