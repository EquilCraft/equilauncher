//! JSON bodies of the launcher API, field for field as in
//! `docs/openapi.yaml`.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use url::Url;
use uuid::Uuid;

use crate::Secret;

/// Error codes of [`ErrorDetail::code`].
pub mod code {
    pub const INVALID_REQUEST: &str = "invalid_request";
    pub const UNAUTHORIZED: &str = "unauthorized";
    pub const FORBIDDEN: &str = "forbidden";
    pub const NOT_FOUND: &str = "not_found";
    pub const SPEC_VERSION_MISMATCH: &str = "spec_version_mismatch";
    pub const INTERNAL: &str = "internal";
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub spec_version: u32,
    pub project: ProjectInfo,
    /// Base URLs of static storage, tried in order.
    pub storage: Vec<Url>,
    /// Ed25519 public key, base64; only for trust-on-first-use builds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launcher: Option<LauncherInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LauncherInfo {
    pub required_build: i64,
    /// URL of the SignedRef to the release manifest.
    pub release_url: Url,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct LoginRequest {
    /// The `flow` of the previous step; absent on the first call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<String>,
    /// Entered field values keyed by field id.
    pub values: BTreeMap<String, String>,
}

// The values may hold a password, so only their keys are shown.
impl fmt::Debug for LoginRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoginRequest")
            .field("flow", &self.flow)
            .field("values", &self.values.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum LoginResponse {
    Step { flow: String, step: Step },
    Done { tokens: Tokens, account: Account },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Form,
    External,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(rename = "type")]
    pub kind: StepKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// The inputs of a `form`. Empty for `external`, and for a `form` with a
    /// `poll_interval` that the player completes outside the launcher only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Field>,
    /// The URL to open in the browser; for `external`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<Url>,
    /// Seconds between polls; for `external`, and for a `form` step that the
    /// player can also complete outside the launcher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_interval: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Text,
    Password,
    Code,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: FieldKind,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tokens {
    pub access_token: Secret,
    /// Seconds until the access token expires.
    pub expires_in: u64,
    pub refresh_token: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogoutRequest {
    pub refresh_token: Secret,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub uuid: Uuid,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_url: Option<Url>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileList {
    pub profiles: Vec<ProfileInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The Minecraft version of the profile, copied by the backend from the
    /// manifest's `minecraft_version`, e.g. `1.20.1`. Display text only: the
    /// launcher never parses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// A test profile: listed only to players with the right to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub test: bool,
    /// The profile's server is under maintenance. The launcher marks it; the
    /// backend decides whether joining is refused or left to the game server.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub maintenance: bool,
    /// Text for the player, shown verbatim. Meaningful only with
    /// `maintenance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_message: Option<String>,
    /// URL of the SignedRef to the profile manifest. For a test profile it
    /// carries an access query.
    pub manifest_url: Url,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSession {
    pub profile_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSession {
    pub id: String,
    pub game_token: Secret,
    /// Seconds until the session expires if it is not extended.
    pub expires_in: u64,
    /// Seconds between extend calls while the game runs.
    pub extend_interval: u64,
    /// Extra profile placeholders.
    pub values: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtendedSession {
    pub expires_in: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// One of the [`code`] constants.
    pub code: String,
    /// Text for the player, shown verbatim.
    pub message: String,
}

impl ErrorBody {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            error: ErrorDetail {
                code: code.to_owned(),
                message: message.into(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Parses `value`, checks it, and checks it serializes back unchanged.
    fn round_trip<T>(value: serde_json::Value) -> T
    where
        T: Serialize + for<'de> Deserialize<'de>,
    {
        let parsed: T = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(&parsed).unwrap(), value);
        parsed
    }

    #[test]
    fn profile_info_version_is_optional() {
        let with: ProfileInfo = round_trip(json!({
            "id": "main",
            "name": "Main server",
            "description": "Survival",
            "version": "1.20.1",
            "manifest_url": "https://cdn.example.org/storage/profiles/main/current.json"
        }));
        assert_eq!(with.version.as_deref(), Some("1.20.1"));

        // Without the key it parses to `None` and is not written back.
        let without: ProfileInfo = round_trip(json!({
            "id": "main",
            "name": "Main server",
            "manifest_url": "https://cdn.example.org/storage/profiles/main/current.json"
        }));
        assert_eq!(without.version, None);
    }

    #[test]
    fn profile_info_test_is_omitted_when_false() {
        let url = "https://cdn.example.org/storage/test/profiles/dev/current.json?key=abc";
        let test: ProfileInfo = round_trip(json!({
            "id": "dev",
            "name": "Dev",
            "test": true,
            "manifest_url": url
        }));
        assert!(test.test);

        let public: ProfileInfo = round_trip(json!({
            "id": "main",
            "name": "Main",
            "manifest_url": "https://cdn.example.org/storage/profiles/main/current.json"
        }));
        assert!(!public.test);
        // An explicit `false` parses but is not written back.
        let explicit: ProfileInfo = serde_json::from_value(json!({
            "id": "main",
            "name": "Main",
            "test": false,
            "manifest_url": "https://cdn.example.org/storage/profiles/main/current.json"
        }))
        .unwrap();
        assert!(
            !serde_json::to_value(&explicit)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("test")
        );
    }

    #[test]
    fn profile_info_maintenance_with_message() {
        let url = "https://cdn.example.org/storage/profiles/main/current.json";
        let info: ProfileInfo = round_trip(json!({
            "id": "main",
            "name": "Main",
            "maintenance": true,
            "maintenance_message": "До 18:00",
            "manifest_url": url
        }));
        assert!(info.maintenance);
        assert_eq!(info.maintenance_message.as_deref(), Some("До 18:00"));
    }

    #[test]
    fn profile_info_maintenance_without_message() {
        let url = "https://cdn.example.org/storage/profiles/main/current.json";
        let info: ProfileInfo = round_trip(json!({
            "id": "main",
            "name": "Main",
            "maintenance": true,
            "manifest_url": url
        }));
        assert!(info.maintenance);
        assert_eq!(info.maintenance_message, None);
    }

    #[test]
    fn profile_info_maintenance_keys_are_optional_and_omitted() {
        let url = "https://cdn.example.org/storage/profiles/main/current.json";
        // Absent keys parse to `false` / `None` and are not written back.
        let absent: ProfileInfo = round_trip(json!({
            "id": "main",
            "name": "Main",
            "manifest_url": url
        }));
        assert!(!absent.maintenance);
        assert_eq!(absent.maintenance_message, None);

        // An explicit `false` parses but is not written back.
        let explicit: ProfileInfo = serde_json::from_value(json!({
            "id": "main",
            "name": "Main",
            "maintenance": false,
            "manifest_url": url
        }))
        .unwrap();
        assert!(!explicit.maintenance);
        let written = serde_json::to_value(&explicit).unwrap();
        let object = written.as_object().unwrap();
        assert!(!object.contains_key("maintenance"));
        assert!(!object.contains_key("maintenance_message"));
    }

    #[test]
    fn meta_examples() {
        let meta: Meta = round_trip(json!({
            "spec_version": 1,
            "project": {"name": "Example"},
            "storage": ["https://cdn.example.org/storage/"],
            "launcher": {
                "required_build": 42,
                "release_url": "https://cdn.example.org/storage/launcher/current.json"
            }
        }));
        assert_eq!(meta.launcher.unwrap().required_build, 42);

        let meta: Meta = round_trip(json!({
            "spec_version": 1,
            "project": {"name": "Demo"},
            "storage": ["http://127.0.0.1:8080/storage/"],
            "public_key": "AAAA"
        }));
        assert_eq!(meta.public_key.as_deref(), Some("AAAA"));
        assert!(meta.launcher.is_none());
    }

    #[test]
    fn login_request_debug_hides_values() {
        let request: LoginRequest = round_trip(json!({
            "values": {"username": "Steve", "password": "hunter2"}
        }));
        let text = format!("{request:?}");
        assert!(
            !text.contains("hunter2") && !text.contains("Steve"),
            "{text}"
        );
        assert!(text.contains("password"), "{text}");
        let request: LoginRequest = round_trip(json!({"flow": "f-1", "values": {}}));
        assert_eq!(request.flow.as_deref(), Some("f-1"));
    }

    #[test]
    fn login_responses() {
        let done: LoginResponse = round_trip(json!({
            "status": "done",
            "tokens": {
                "access_token": "eyJhbGciOi",
                "expires_in": 900,
                "refresh_token": "r1-4f9c"
            },
            "account": {
                "uuid": "8667ba71-b85a-4004-af54-457a9734eed7",
                "username": "Steve"
            }
        }));
        let LoginResponse::Done { tokens, account } = done else {
            panic!("expected done");
        };
        assert_eq!(tokens.access_token.expose(), "eyJhbGciOi");
        assert_eq!(account.username, "Steve");

        let form: LoginResponse = round_trip(json!({
            "status": "step",
            "flow": "f-81b2",
            "step": {
                "type": "form",
                "title": "Two-factor authentication",
                "message": "Enter the code from your authenticator app.",
                "fields": [{"id": "code", "type": "code", "label": "Code"}]
            }
        }));
        let LoginResponse::Step { flow, step } = form else {
            panic!("expected step");
        };
        assert_eq!(flow, "f-81b2");
        assert_eq!(step.kind, StepKind::Form);
        assert_eq!(step.fields[0].kind, FieldKind::Code);

        let external: LoginResponse = round_trip(json!({
            "status": "step",
            "flow": "f-77a0",
            "step": {
                "type": "external",
                "title": "Log in with Discord",
                "url": "https://backend.example.org/oauth/start?flow=f-77a0",
                "poll_interval": 2.0
            }
        }));
        let LoginResponse::Step { step, .. } = external else {
            panic!("expected step");
        };
        assert_eq!(step.poll_interval, Some(2.0));
    }

    #[test]
    fn an_image_step_is_rejected() {
        assert!(serde_json::from_value::<Step>(json!({"type": "image"})).is_err());
        assert!(
            serde_json::from_value::<LoginResponse>(json!({
                "status": "step",
                "flow": "f-1",
                "step": {
                    "type": "image",
                    "fields": [{"id": "answer", "type": "text", "label": "Answer"}]
                }
            }))
            .is_err()
        );
    }

    #[test]
    fn a_form_step_may_have_no_fields() {
        let step: Step = round_trip(json!({
            "type": "form",
            "title": "Двухфакторная проверка",
            "message": "Нажмите «Да, это я» в сообщении бота.",
            "poll_interval": 2.0
        }));
        assert_eq!(step.kind, StepKind::Form);
        assert!(step.fields.is_empty());
        assert_eq!(step.poll_interval, Some(2.0));
    }

    #[test]
    fn integer_poll_interval_is_accepted() {
        let step: Step =
            serde_json::from_value(json!({"type": "external", "poll_interval": 2})).unwrap();
        assert_eq!(step.poll_interval, Some(2.0));
    }

    #[test]
    fn profile_and_session_examples() {
        let list: ProfileList = round_trip(json!({
            "profiles": [{
                "id": "main",
                "name": "Main server",
                "description": "Survival, 1.20.1",
                "manifest_url": "https://cdn.example.org/storage/profiles/main/current.json"
            }]
        }));
        assert_eq!(list.profiles[0].id, "main");

        let _: CreateSession = round_trip(json!({"profile_id": "main"}));
        let session: GameSession = round_trip(json!({
            "id": "s-3d51",
            "game_token": "g-9a7e",
            "expires_in": 120,
            "extend_interval": 60,
            "values": {"auth_url": "http://127.0.0.1:8080/yggdrasil"}
        }));
        assert_eq!(session.game_token.expose(), "g-9a7e");
        assert!(!format!("{session:?}").contains("g-9a7e"));
        let _: ExtendedSession = round_trip(json!({"expires_in": 120}));
        let _: RefreshRequest = round_trip(json!({"refresh_token": "r1"}));
        let _: LogoutRequest = round_trip(json!({"refresh_token": "r1"}));
    }

    #[test]
    fn error_body() {
        let body: ErrorBody = round_trip(json!({
            "error": {"code": "unauthorized", "message": "The access token has expired."}
        }));
        assert_eq!(
            body,
            ErrorBody::new(code::UNAUTHORIZED, "The access token has expired.")
        );
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let account: Account = serde_json::from_value(json!({
            "uuid": "8667ba71-b85a-4004-af54-457a9734eed7",
            "username": "Steve",
            "extra": true
        }))
        .unwrap();
        assert_eq!(account.username, "Steve");
    }
}
