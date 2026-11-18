//! Spec-version check, login steps, refresh, logout and the account.

use std::sync::Arc;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{FromRequestParts, Path, Request, State};
use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use equil_api::wire::{
    Account, Field, FieldKind, LoginRequest, LoginResponse, LogoutRequest, RefreshRequest, Step,
    StepImage, StepKind, Tokens, code,
};
use equil_api::{SPEC_VERSION, SPEC_VERSION_HEADER};
use serde::de::DeserializeOwned;

use super::state::{AppState, FlowError, Next as FlowNext};
use super::{ApiError, ExtraStep};

/// A 1x1 white PNG, the demo captcha.
const DEMO_IMAGE_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGP4DwQACfsD/fteaysAAAAASUVORK5CYII=";

/// Every launcher route needs `Equil-Spec-Version: 1`.
pub(super) async fn require_spec_version(request: Request, next: Next) -> Response {
    let matches = request
        .headers()
        .get(SPEC_VERSION_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value == SPEC_VERSION.to_string());
    if matches {
        next.run(request).await
    } else {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            code::SPEC_VERSION_MISMATCH,
            format!("This backend speaks spec version {SPEC_VERSION}; update the launcher."),
        )
        .into_response()
    }
}

/// The account behind the request's `Authorization: Bearer` access token.
pub(super) struct Authed {
    pub account: Account,
    pub access_token: String,
}

impl FromRequestParts<Arc<AppState>> for Authed {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or_else(|| ApiError::unauthorized("The access token is missing."))?;
        let account = state
            .authenticate(token)
            .ok_or_else(|| ApiError::unauthorized("The access token has expired."))?;
        Ok(Self {
            account,
            access_token: token.to_owned(),
        })
    }
}

/// Bodies are parsed here, not by an extractor, so a bad one gets the
/// launcher API error format.
pub(super) fn parse_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body)
        .map_err(|e| ApiError::invalid_request(format!("The request body is not valid: {e}.")))
}

pub(super) async fn login(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Result<Json<LoginResponse>, ApiError> {
    let request: LoginRequest = parse_body(&body)?;
    let Some(flow) = request.flow else {
        let flow = state.new_flow();
        return Ok(Json(LoginResponse::Step {
            flow,
            step: credentials_step(),
        }));
    };
    match state.advance(&flow, &request.values) {
        Ok(FlowNext::Extra(extra)) => {
            let step = extra_step(&state, extra, &flow);
            Ok(Json(LoginResponse::Step { flow, step }))
        }
        Ok(FlowNext::Done(account)) => {
            let tokens = state.issue_tokens(&account.username);
            Ok(Json(LoginResponse::Done { tokens, account }))
        }
        Err(FlowError::UnknownFlow) => Err(ApiError::invalid_request("Unknown login flow.")),
        Err(FlowError::MissingUsername) => {
            Err(ApiError::invalid_request("The username must not be empty."))
        }
        Err(FlowError::MissingField(id)) => Err(ApiError::invalid_request(format!(
            "The field \"{id}\" is missing."
        ))),
    }
}

fn field(id: &str, kind: FieldKind, label: &str) -> Field {
    Field {
        id: id.to_owned(),
        kind,
        label: label.to_owned(),
    }
}

fn credentials_step() -> Step {
    Step {
        kind: StepKind::Form,
        title: Some("Log in".to_owned()),
        message: None,
        fields: vec![
            field("username", FieldKind::Text, "Username"),
            field("password", FieldKind::Password, "Password"),
        ],
        image: None,
        url: None,
        poll_interval: None,
    }
}

fn extra_step(state: &AppState, extra: ExtraStep, flow: &str) -> Step {
    let mut step = Step {
        kind: StepKind::Form,
        title: None,
        message: None,
        fields: Vec::new(),
        image: None,
        url: None,
        poll_interval: None,
    };
    match extra {
        ExtraStep::Form => {
            step.title = Some("Extra check".to_owned());
            step.message = Some("The demo accepts any code.".to_owned());
            step.fields = vec![field("code", FieldKind::Code, "Code")];
        }
        ExtraStep::Image => {
            step.kind = StepKind::Image;
            step.title = Some("Captcha".to_owned());
            step.message = Some("The demo accepts any answer.".to_owned());
            step.fields = vec![field("answer", FieldKind::Text, "Answer")];
            step.image = Some(StepImage {
                media_type: "image/png".to_owned(),
                data: DEMO_IMAGE_PNG.to_owned(),
            });
        }
        ExtraStep::External => {
            step.kind = StepKind::External;
            step.title = Some("Confirm in the browser".to_owned());
            step.message = Some("Open the link to confirm the login.".to_owned());
            // The base URL ends with `/` and the flow id is URL-safe.
            step.url = state.base_url.join(&format!("demo/external/{flow}")).ok();
            step.poll_interval = Some(1.0);
        }
    }
    step
}

/// The page a player opens for the external step.
pub(super) async fn confirm_external(
    State(state): State<Arc<AppState>>,
    Path(flow): Path<String>,
) -> Result<Html<&'static str>, ApiError> {
    if state.confirm_external(&flow) {
        Ok(Html(
            "<!doctype html><title>Login</title><p>Confirmed. You can return to the launcher.</p>",
        ))
    } else {
        Err(ApiError::not_found("Unknown login flow."))
    }
}

pub(super) async fn refresh(
    State(state): State<Arc<AppState>>,
    body: Bytes,
) -> Result<Json<Tokens>, ApiError> {
    let request: RefreshRequest = parse_body(&body)?;
    state
        .refresh(request.refresh_token.expose())
        .map(Json)
        .ok_or_else(|| ApiError::forbidden("The session has ended. Log in again."))
}

pub(super) async fn logout(
    State(state): State<Arc<AppState>>,
    authed: Authed,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let request: LogoutRequest = parse_body(&body)?;
    state.logout(&authed.access_token, request.refresh_token.expose());
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn account(authed: Authed) -> Json<Account> {
    Json(authed.account)
}
