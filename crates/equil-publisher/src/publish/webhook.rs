//! The optional webhook, called once everything is published.

use serde::Serialize;
use url::Url;

use super::mojang::http_client;
use super::{ProfileReport, PublishError};

#[derive(Serialize)]
struct Payload<'a> {
    profiles: Vec<Entry<'a>>,
}

#[derive(Serialize)]
struct Entry<'a> {
    id: &'a str,
    sequence: u64,
    changed: bool,
    test: bool,
}

/// POSTs `{"profiles":[{"id","sequence","changed","test"}]}`. The URL may carry a
/// secret, so it is never put into an error.
pub(crate) async fn notify(url: &Url, profiles: &[ProfileReport]) -> Result<(), PublishError> {
    let payload = Payload {
        profiles: profiles
            .iter()
            .map(|p| Entry {
                id: p.id.as_str(),
                sequence: p.sequence,
                changed: p.changed,
                test: p.test,
            })
            .collect(),
    };
    let response = http_client()?
        .post(url.clone())
        .json(&payload)
        .send()
        .await
        .map_err(|e| PublishError::Webhook(e.without_url().to_string()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(PublishError::Webhook(format!("HTTP {status}")));
    }
    tracing::info!("webhook called");
    Ok(())
}
