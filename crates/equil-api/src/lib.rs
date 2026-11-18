//! Wire types of the launcher API (`docs/openapi.yaml`) shared by the
//! launcher, the demo backend and tests.

pub mod client;
mod secret;
pub mod wire;
pub mod yggdrasil;

pub use secret::Secret;

/// The spec version this crate speaks. It must match the backend's exactly.
pub const SPEC_VERSION: u32 = 1;

/// The request header that carries [`SPEC_VERSION`].
pub const SPEC_VERSION_HEADER: &str = "Equil-Spec-Version";
