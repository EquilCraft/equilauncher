//! The HTTP client of the launcher API (`docs/openapi.yaml`).

use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Method, RequestBuilder, Response};
use serde::de::DeserializeOwned;
use url::Url;

use crate::wire::{
    Account, CreateSession, ErrorBody, ExtendedSession, GameSession, LoginRequest, LoginResponse,
    LogoutRequest, Meta, ProfileInfo, ProfileList, RefreshRequest, Tokens,
};
use crate::{SPEC_VERSION, SPEC_VERSION_HEADER, Secret};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The backend answered with an error in the launcher API format. The
    /// message is for the player and is shown verbatim.
    #[error("{message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    /// A non-success status without a launcher API error body.
    #[error("the backend answered with HTTP status {status}")]
    Status { status: u16 },
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("the backend sent an unreadable answer: {0}")]
    Decode(String),
    #[error("the backend speaks spec version {backend}, this launcher speaks {launcher}")]
    SpecMismatch { backend: u32, launcher: u32 },
    #[error("invalid URL: {0}")]
    Url(#[from] url::ParseError),
}

impl ClientError {
    /// True for HTTP 401: the access token is missing or has expired.
    pub fn is_unauthorized(&self) -> bool {
        matches!(
            self,
            Self::Api { status: 401, .. } | Self::Status { status: 401 }
        )
    }
}

/// A client of one backend. Cloning is cheap and shares the connections.
/// There are no retries; the caller decides.
#[derive(Debug, Clone)]
pub struct ApiClient {
    http: reqwest::Client,
    base: Url,
}

impl ApiClient {
    /// `base_url` is the backend root; a missing trailing `/` is added.
    pub fn new(mut base_url: Url) -> Result<Self, ClientError> {
        if base_url.cannot_be_a_base() {
            return Err(url::ParseError::RelativeUrlWithCannotBeABaseBase.into());
        }
        if !base_url.path().ends_with('/') {
            let path = format!("{}/", base_url.path());
            base_url.set_path(&path);
        }
        let mut headers = HeaderMap::new();
        headers.insert(SPEC_VERSION_HEADER, HeaderValue::from(SPEC_VERSION));
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("equilauncher/", env!("CARGO_PKG_VERSION")))
            .default_headers(headers)
            .build()?;
        Ok(Self {
            http,
            base: base_url,
        })
    }

    /// The normalized backend root, always ending with `/`.
    pub fn base_url(&self) -> &Url {
        &self.base
    }

    /// Fails with [`ClientError::SpecMismatch`] when the backend speaks
    /// another spec version.
    pub async fn meta(&self) -> Result<Meta, ClientError> {
        let meta: Meta = self.json(self.request(Method::GET, &["meta"])?).await?;
        if meta.spec_version != SPEC_VERSION {
            return Err(ClientError::SpecMismatch {
                backend: meta.spec_version,
                launcher: SPEC_VERSION,
            });
        }
        Ok(meta)
    }

    pub async fn login(&self, request: &LoginRequest) -> Result<LoginResponse, ClientError> {
        let builder = self.request(Method::POST, &["auth", "login"])?;
        self.json(builder.json(request)).await
    }

    pub async fn refresh(&self, refresh_token: &Secret) -> Result<Tokens, ClientError> {
        let body = RefreshRequest {
            refresh_token: refresh_token.clone(),
        };
        let builder = self.request(Method::POST, &["auth", "refresh"])?;
        self.json(builder.json(&body)).await
    }

    pub async fn logout(&self, access: &Secret, refresh: &Secret) -> Result<(), ClientError> {
        let body = LogoutRequest {
            refresh_token: refresh.clone(),
        };
        let builder = self
            .request(Method::POST, &["auth", "logout"])?
            .bearer_auth(access.expose());
        self.empty(builder.json(&body)).await
    }

    pub async fn account(&self, access: &Secret) -> Result<Account, ClientError> {
        let builder = self
            .request(Method::GET, &["account"])?
            .bearer_auth(access.expose());
        self.json(builder).await
    }

    pub async fn profiles(&self, access: &Secret) -> Result<Vec<ProfileInfo>, ClientError> {
        let builder = self
            .request(Method::GET, &["profiles"])?
            .bearer_auth(access.expose());
        let list: ProfileList = self.json(builder).await?;
        Ok(list.profiles)
    }

    pub async fn create_session(
        &self,
        access: &Secret,
        profile_id: &str,
    ) -> Result<GameSession, ClientError> {
        let body = CreateSession {
            profile_id: profile_id.to_owned(),
        };
        let builder = self
            .request(Method::POST, &["sessions"])?
            .bearer_auth(access.expose());
        self.json(builder.json(&body)).await
    }

    pub async fn extend_session(
        &self,
        access: &Secret,
        id: &str,
    ) -> Result<ExtendedSession, ClientError> {
        let builder = self
            .request(Method::POST, &["sessions", id, "extend"])?
            .bearer_auth(access.expose());
        self.json(builder).await
    }

    pub async fn revoke_session(&self, access: &Secret, id: &str) -> Result<(), ClientError> {
        let builder = self
            .request(Method::DELETE, &["sessions", id])?
            .bearer_auth(access.expose());
        self.empty(builder).await
    }

    /// A request to `segments` under the base URL; each segment is
    /// percent-encoded.
    fn request(&self, method: Method, segments: &[&str]) -> Result<RequestBuilder, ClientError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|()| url::ParseError::RelativeUrlWithCannotBeABaseBase)?
            .pop_if_empty()
            .extend(segments);
        Ok(self.http.request(method, url))
    }

    async fn json<T: DeserializeOwned>(&self, builder: RequestBuilder) -> Result<T, ClientError> {
        let response = check(builder.send().await?).await?;
        let bytes = response.bytes().await?;
        serde_json::from_slice(&bytes).map_err(|e| ClientError::Decode(e.to_string()))
    }

    async fn empty(&self, builder: RequestBuilder) -> Result<(), ClientError> {
        check(builder.send().await?).await?;
        Ok(())
    }
}

/// Turns a non-success response into [`ClientError::Api`] or
/// [`ClientError::Status`].
async fn check(response: Response) -> Result<Response, ClientError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let status = status.as_u16();
    let body = response.bytes().await.unwrap_or_default();
    Err(match serde_json::from_slice::<ErrorBody>(&body) {
        Ok(ErrorBody { error }) => ClientError::Api {
            status,
            code: error.code,
            message: error.message,
        },
        Err(_) => ClientError::Status { status },
    })
}
