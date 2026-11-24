//! Wire types of the optional Yggdrasil section (`/yggdrasil` in
//! `docs/openapi.yaml`), needed by authlib-injector or a patched authlib.
//! Unlike the launcher API, its JSON is camelCase.

use serde::{Deserialize, Serialize};

use crate::Secret;

/// Error classes of [`YggdrasilError::error`].
pub mod error_class {
    pub const FORBIDDEN_OPERATION: &str = "ForbiddenOperationException";
    pub const ILLEGAL_ARGUMENT: &str = "IllegalArgumentException";
}

/// The API metadata authlib-injector reads from the section root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub meta: ServerMeta,
    /// Domains skin and cape textures may be loaded from.
    pub skin_domains: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerMeta {
    pub server_name: String,
    pub implementation_name: String,
    pub implementation_version: String,
}

/// A join announcement of the game client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JoinRequest {
    /// The game token of a game session.
    pub access_token: Secret,
    /// The player's UUID without dashes.
    pub selected_profile: String,
    pub server_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameProfile {
    /// The UUID without dashes.
    pub id: String,
    pub name: String,
    /// Always written, as `[]` when there are none, because the Yggdrasil
    /// protocol always has the key (docs/en/spec/conventions.md, JSON).
    #[serde(default)]
    pub properties: Vec<Property>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Property {
    pub name: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// A profile without properties, as the lookup by names returns it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct YggdrasilError {
    /// One of the [`error_class`] constants.
    pub error: String,
    pub error_message: String,
}

impl YggdrasilError {
    pub fn new(error: &str, message: impl Into<String>) -> Self {
        Self {
            error: error.to_owned(),
            error_message: message.into(),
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
    fn metadata_is_camel_case_without_a_key() {
        let metadata: Metadata = round_trip(json!({
            "meta": {
                "serverName": "Demo",
                "implementationName": "equilauncher demo backend",
                "implementationVersion": "0.1.0"
            },
            "skinDomains": []
        }));
        assert_eq!(metadata.meta.server_name, "Demo");
    }

    #[test]
    fn join_request_hides_the_token() {
        let request: JoinRequest = round_trip(json!({
            "accessToken": "g-secret",
            "selectedProfile": "8667ba71b85a4004af54457a9734eed7",
            "serverId": "3a5f0c5e1d"
        }));
        assert_eq!(request.access_token.expose(), "g-secret");
        assert!(!format!("{request:?}").contains("g-secret"));
    }

    #[test]
    fn an_empty_property_list_is_written() {
        let profile = GameProfile {
            id: "ab".into(),
            name: "Alex".into(),
            properties: Vec::new(),
        };
        assert_eq!(
            serde_json::to_value(profile).unwrap(),
            json!({"id": "ab", "name": "Alex", "properties": []})
        );
    }

    #[test]
    fn profiles_and_errors() {
        let profile: GameProfile = round_trip(json!({
            "id": "8667ba71b85a4004af54457a9734eed7",
            "name": "Steve",
            "properties": [
                {"name": "textures", "value": "AAAA", "signature": "BBBB"},
                {"name": "other", "value": "CCCC"}
            ]
        }));
        assert_eq!(profile.properties[0].signature.as_deref(), Some("BBBB"));
        assert_eq!(profile.properties[1].signature, None);

        // A profile without the list is accepted.
        let bare: GameProfile =
            serde_json::from_value(json!({"id": "ab", "name": "Alex"})).unwrap();
        assert!(bare.properties.is_empty());

        let _: ProfileRef = round_trip(json!({"id": "ab", "name": "Alex"}));
        let error: YggdrasilError = round_trip(json!({
            "error": "ForbiddenOperationException",
            "errorMessage": "Invalid token."
        }));
        assert_eq!(
            error,
            YggdrasilError::new(error_class::FORBIDDEN_OPERATION, "Invalid token.")
        );
    }
}
