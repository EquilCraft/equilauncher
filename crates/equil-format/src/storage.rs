//! Keys of the published storage layout. Keys are `/`-separated and relative
//! to a storage root.

use crate::hash::Blake3Hash;
use crate::paths::ProfileId;

/// Reserved for the launcher release manifest reference.
pub const RELEASE_REF_KEY: &str = "launcher/current.json";

/// Immutable content-addressed object: `objects/<2 hex>/<blake3 hex>`.
pub fn object_key(hash: &Blake3Hash) -> String {
    let hex = hash.to_string();
    format!("objects/{}/{hex}", &hex[..2])
}

/// Mutable pointer to the profile's current manifest. Written last on publish.
pub fn profile_ref_key(id: &ProfileId) -> String {
    format!("profiles/{id}/current.json")
}

/// The profile's ref when it is a test profile. Not publicly readable: the
/// backend hands out signed URLs for it.
pub fn test_profile_ref_key(id: &ProfileId) -> String {
    format!("test/profiles/{id}/current.json")
}

/// The ref key of a profile: under `test/` for a test profile. The one place
/// that chooses between the two keys.
pub fn ref_key(id: &ProfileId, test: bool) -> String {
    if test {
        test_profile_ref_key(id)
    } else {
        profile_ref_key(id)
    }
}
