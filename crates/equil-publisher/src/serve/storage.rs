//! The guard of `/storage/test/`: refs of test profiles are served only with a
//! live key for their own profile. Everything else in storage stays public.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use equil_format::paths::ProfileId;
use url::form_urlencoded;

use super::state::AppState;

/// `path` with its percent-escapes decoded; `None` for a broken escape or
/// bytes that are not UTF-8.
fn percent_decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = path.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The segments of the decoded path, without empty ones and `.`.
fn decoded_segments(path: &str) -> Option<Vec<String>> {
    Some(
        percent_decode(path)?
            .split('/')
            .filter(|segment| !segment.is_empty() && *segment != ".")
            .map(str::to_owned)
            .collect(),
    )
}

/// Answers 403 for anything under `/storage/test/` except the ref of a test
/// profile, asked for with a live key of that profile. The check works on the
/// decoded path, and a ref asked for with any percent-encoding is refused, so
/// an encoded spelling cannot reach what the plain one is refused.
pub(super) async fn guard_test_refs(
    State(state): State<Arc<AppState>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let Some(segments) = decoded_segments(path) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let guarded = matches!(segments.as_slice(), [storage, test, ..] if storage.eq_ignore_ascii_case("storage") && test.eq_ignore_ascii_case("test"));
    // `..` could lead out of the guarded directory and back in.
    if segments.iter().any(|segment| segment == "..") {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !guarded {
        return next.run(request).await;
    }
    let id = match segments.as_slice() {
        // Only the exact lowercase spelling can open: any other case is
        // refused, with or without a key.
        [storage, test, profiles, id, current]
            if storage == "storage"
                && test == "test"
                && profiles == "profiles"
                && current == "current.json"
                && !path.contains('%') =>
        {
            ProfileId::new(id).ok()
        }
        _ => None,
    };
    let opens = id.is_some_and(|id| {
        form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
            .any(|(name, value)| name == "key" && state.ref_key_opens(&value, &id))
    });
    if opens {
        next.run(request).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}
