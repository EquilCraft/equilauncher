//! The published asset list and Mojang's asset index.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::hash::Blake3Hash;
use crate::manifest::ObjectRef;
use crate::{FORMAT_VERSION, FormatError, encode_json, parse_json};

/// One Mojang asset object. `sha1` is Mojang's hash (lowercase hex), which
/// names the object in the player's `assets/objects`; `hash` is the BLAKE3
/// that names it in project storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetObject {
    pub sha1: String,
    pub hash: Blake3Hash,
    pub size: u64,
}

/// Published per asset index: the index itself (an object in storage) and the
/// objects it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetList {
    pub format: u32,
    pub index_id: String,
    pub index: ObjectRef,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub objects: Vec<AssetObject>,
}

impl AssetList {
    pub fn new(index_id: String, index: ObjectRef, objects: Vec<AssetObject>) -> Self {
        Self {
            format: FORMAT_VERSION,
            index_id,
            index,
            objects,
        }
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, FormatError> {
        parse_json(bytes)
    }

    pub fn to_json(&self) -> Vec<u8> {
        encode_json(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MojangObject {
    pub hash: String,
    pub size: u64,
}

/// Mojang's asset index (`assets/indexes/<id>.json`). It has no `format`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct MojangIndex {
    pub objects: BTreeMap<String, MojangObject>,
    /// Pre-1.7 style: objects are also laid out under `assets/virtual/<id>`.
    #[serde(default, rename = "virtual")]
    pub is_virtual: bool,
    /// 1.5.2 style: objects are also laid out under the game's `resources`.
    #[serde(default)]
    pub map_to_resources: bool,
}

impl MojangIndex {
    pub fn from_json(bytes: &[u8]) -> Result<Self, FormatError> {
        Ok(serde_json::from_slice(bytes)?)
    }
}
