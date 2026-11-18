// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

mod support;

use std::time::Duration;

use equil_api::Secret;
use equil_api::wire::{Account, GameSession, Tokens};
use equil_api::yggdrasil::{GameProfile, JoinRequest, Metadata, ProfileRef, YggdrasilError};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use support::Fixture;
use support::backend::{Backend, start};

const JOIN: &str = "yggdrasil/sessionserver/session/minecraft/join";
const HAS_JOINED: &str = "yggdrasil/sessionserver/session/minecraft/hasJoined";

/// A demo backend with a published storage.
async fn backend() -> (Fixture, Backend) {
    let fx = Fixture::new();
    fx.publish().await;
    let backend = start(fx.storage.clone(), None).await;
    (fx, backend)
}

fn undashed(account: &Account) -> String {
    account.uuid.simple().to_string()
}

impl Backend {
    /// Logs in and starts a game session, like the launcher does.
    async fn player(&self, name: &str) -> (Tokens, Account, GameSession) {
        let (tokens, account) = self.login(name).await;
        let session: GameSession = self
            .authed(Method::POST, "sessions", &tokens.access_token)
            .json(&json!({"profile_id": "alpha"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        (tokens, account, session)
    }

    /// A Yggdrasil request: no spec header, as authlib sends none.
    fn ygg(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        self.client.request(method, self.url(path))
    }

    /// A Yggdrasil request with query parameters.
    fn ygg_query(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
    ) -> reqwest::RequestBuilder {
        let mut url = self.url(path);
        url.query_pairs_mut().extend_pairs(query);
        self.client.request(method, url)
    }

    async fn join(&self, token: &str, profile: &str, server_id: &str) -> Response {
        self.ygg(Method::POST, JOIN)
            .json(&JoinRequest {
                access_token: Secret::new(token),
                selected_profile: profile.to_owned(),
                server_id: server_id.to_owned(),
            })
            .send()
            .await
            .unwrap()
    }

    async fn has_joined(&self, username: &str, server_id: &str) -> Response {
        self.ygg_query(
            Method::GET,
            HAS_JOINED,
            &[("username", username), ("serverId", server_id)],
        )
        .send()
        .await
        .unwrap()
    }
}

async fn forbidden(response: Response) -> YggdrasilError {
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let error: YggdrasilError = response.json().await.unwrap();
    assert_eq!(error.error, "ForbiddenOperationException");
    assert!(!error.error_message.is_empty());
    error
}

#[tokio::test]
async fn metadata_has_no_signature_key() {
    let (_fx, backend) = backend().await;
    for path in ["yggdrasil", "yggdrasil/"] {
        let response = backend.ygg(Method::GET, path).send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        let value: Value = response.json().await.unwrap();
        assert!(value.get("signaturePublickey").is_none(), "{value}");
        let metadata: Metadata = serde_json::from_value(value).unwrap();
        assert_eq!(metadata.meta.server_name, "equilauncher demo");
        assert_eq!(
            metadata.meta.implementation_name,
            "equilauncher demo backend"
        );
        assert!(!metadata.meta.implementation_version.is_empty());
        assert!(metadata.skin_domains.is_empty());
    }
}

#[tokio::test]
async fn the_session_auth_url_is_the_metadata_url() {
    let (_fx, backend) = backend().await;
    let (_, _, session) = backend.player("Steve").await;
    let auth_url = session.values["auth_url"].clone();
    let response = backend.client.get(auth_url).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    response.json::<Metadata>().await.unwrap();
}

#[tokio::test]
async fn join_with_the_game_token_then_has_joined_returns_the_profile() {
    let (_fx, backend) = backend().await;
    let (_, account, session) = backend.player("Steve").await;

    let response = backend
        .join(session.game_token.expose(), &undashed(&account), "srv-1")
        .await;
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = backend.has_joined("Steve", "srv-1").await;
    assert_eq!(response.status(), StatusCode::OK);
    let profile: GameProfile = response.json().await.unwrap();
    assert_eq!(profile.id, undashed(&account));
    assert_eq!(profile.name, "Steve");
    // No textures are served.
    assert!(profile.properties.is_empty());

    // The server may also pass the client's address.
    let response = backend
        .ygg_query(
            Method::GET,
            HAS_JOINED,
            &[
                ("username", "Steve"),
                ("serverId", "srv-1"),
                ("ip", "127.0.0.1"),
            ],
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn has_joined_needs_the_same_server_id_and_player() {
    let (_fx, backend) = backend().await;
    let (_, steve, session) = backend.player("Steve").await;
    backend.player("Alex").await;
    backend
        .join(session.game_token.expose(), &undashed(&steve), "srv-1")
        .await;

    // A wrong server id, another player and a stranger all get 204.
    for (username, server_id) in [("Steve", "srv-2"), ("Alex", "srv-1"), ("Nobody", "srv-1")] {
        let response = backend.has_joined(username, server_id).await;
        assert_eq!(
            response.status(),
            StatusCode::NO_CONTENT,
            "{username} {server_id}"
        );
    }
    // Missing parameters are a bad request.
    let response = backend
        .ygg_query(Method::GET, HAS_JOINED, &[("username", "Steve")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let error: YggdrasilError = response.json().await.unwrap();
    assert_eq!(error.error, "IllegalArgumentException");
}

#[tokio::test]
async fn a_later_join_replaces_the_earlier_server_id() {
    let (_fx, backend) = backend().await;
    let (_, account, session) = backend.player("Steve").await;
    let token = session.game_token.expose();
    backend.join(token, &undashed(&account), "srv-1").await;
    backend.join(token, &undashed(&account), "srv-2").await;
    assert_eq!(
        backend.has_joined("Steve", "srv-1").await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        backend.has_joined("Steve", "srv-2").await.status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn join_is_refused_after_the_session_is_revoked() {
    let (_fx, backend) = backend().await;
    let (tokens, account, session) = backend.player("Steve").await;
    let path = format!("sessions/{}", session.id);
    let response = backend
        .authed(Method::DELETE, &path, &tokens.access_token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = backend
        .join(session.game_token.expose(), &undashed(&account), "srv-1")
        .await;
    forbidden(response).await;
    assert_eq!(
        backend.has_joined("Steve", "srv-1").await.status(),
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn join_is_refused_after_the_session_expired() {
    let fx = Fixture::new();
    fx.publish().await;
    let backend = support::backend::start_with(
        fx.storage.clone(),
        None,
        Duration::from_secs(900),
        Duration::from_secs(1),
    )
    .await;
    let (_, account, session) = backend.player("Steve").await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let response = backend
        .join(session.game_token.expose(), &undashed(&account), "srv-1")
        .await;
    forbidden(response).await;
}

#[tokio::test]
async fn join_refuses_a_bad_token_or_someone_elses_profile() {
    let (_fx, backend) = backend().await;
    let (tokens, steve, session) = backend.player("Steve").await;
    let (_, alex, _) = backend.player("Alex").await;

    // An unknown token, and the launcher access token (not a game token).
    for token in ["g-unknown", tokens.access_token.expose()] {
        let response = backend.join(token, &undashed(&steve), "srv-1").await;
        forbidden(response).await;
    }
    // Steve's token for Alex's UUID, and for a made-up one.
    for profile in [undashed(&alex), "0".repeat(32)] {
        let response = backend
            .join(session.game_token.expose(), &profile, "srv-1")
            .await;
        forbidden(response).await;
    }
    assert_eq!(
        backend.has_joined("Steve", "srv-1").await.status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        backend.has_joined("Alex", "srv-1").await.status(),
        StatusCode::NO_CONTENT
    );

    // A body that is not JSON.
    let response = backend
        .ygg(Method::POST, JOIN)
        .body("nope")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let error: YggdrasilError = response.json().await.unwrap();
    assert_eq!(error.error, "IllegalArgumentException");
}

#[tokio::test]
async fn a_profile_is_found_by_uuid() {
    let (_fx, backend) = backend().await;
    let (_, account, _) = backend.player("Steve").await;
    let path = format!(
        "yggdrasil/sessionserver/session/minecraft/profile/{}",
        undashed(&account)
    );
    let response = backend.ygg(Method::GET, &path).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let profile: GameProfile = response.json().await.unwrap();
    assert_eq!(profile.id, undashed(&account));
    assert_eq!(profile.name, "Steve");

    // `unsigned` is accepted; there is nothing to sign.
    let response = backend
        .ygg_query(Method::GET, &path, &[("unsigned", "false")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let unknown = "yggdrasil/sessionserver/session/minecraft/profile/".to_owned() + &"0".repeat(32);
    let response = backend.ygg(Method::GET, &unknown).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let invalid = "yggdrasil/sessionserver/session/minecraft/profile/not-a-uuid";
    let response = backend.ygg(Method::GET, invalid).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn names_are_looked_up_in_bulk() {
    let (_fx, backend) = backend().await;
    let (_, steve, _) = backend.player("Steve").await;
    let (_, alex, _) = backend.player("Alex").await;

    let response = backend
        .ygg(Method::POST, "yggdrasil/api/profiles/minecraft")
        .json(&json!(["Steve", "Nobody", "Alex"]))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut found: Vec<ProfileRef> = response.json().await.unwrap();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(
        found,
        [
            ProfileRef {
                id: undashed(&alex),
                name: "Alex".to_owned()
            },
            ProfileRef {
                id: undashed(&steve),
                name: "Steve".to_owned()
            },
        ]
    );

    let response = backend
        .ygg(Method::POST, "yggdrasil/api/profiles/minecraft")
        .json(&json!({"not": "a list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn there_is_no_certificates_endpoint() {
    let (_fx, backend) = backend().await;
    let (_, _, session) = backend.player("Steve").await;
    let response = backend
        .ygg(
            Method::POST,
            "yggdrasil/minecraftservices/player/certificates",
        )
        .bearer_auth(session.game_token.expose())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}
