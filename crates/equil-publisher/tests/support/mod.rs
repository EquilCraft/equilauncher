//! A fixture client repository and helpers to inspect published storage.

// Each test binary uses a subset of these helpers.
#![allow(dead_code, clippy::unwrap_used)]

pub mod backend;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use equil_format::manifest::Manifest;
use equil_format::paths::ProfileId;
use equil_format::sign::SecretKey;
use equil_format::signed_ref::SignedRef;
use equil_format::storage::{object_key, profile_ref_key};
use equil_publisher::publish::{PublishOptions, PublishReport, publish};
use object_store::ObjectStore;
use object_store::local::LocalFileSystem;
use tempfile::TempDir;

pub const SHARED_LIB: &[u8] = b"library shared by both profiles";

const ALPHA_TOML: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]
natives_dir = "natives"
strict = ["mods"]

[java]
dir = "runtimes/java17"
executable = "bin/java"

[[mod_groups]]
id = "minimap"
name = "Minimap"
enabled = true
files = ["mods/minimap.jar"]

[[platforms]]
os = "windows"
natives_dir = "natives/windows"
files = ["natives/windows"]

[platforms.java]
dir = "runtimes/zulu17"
"#;

const BETA_TOML: &str = r#"
main_class = "net.minecraft.Main"
classpath = ["libraries/lib.jar"]

[java]
dir = "runtimes/java17"
executable = "bin/java"
"#;

/// Two profiles that share a client file and the `runtimes/java17` Java
/// edition. `alpha` has a strict `mods` directory, a mod group, Windows-only
/// natives and the `runtimes/zulu17` edition on Windows; `beta` has none of
/// these. Runtimes exist for linux-x86_64 and windows-x86_64 only.
pub struct Fixture {
    _dir: TempDir,
    pub repo: PathBuf,
    pub storage: PathBuf,
}

impl Fixture {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let storage = dir.path().join("storage");
        let fixture = Fixture {
            _dir: dir,
            repo,
            storage,
        };
        fixture.write("alpha/profile.toml", ALPHA_TOML.as_bytes());
        fixture.write("alpha/client/libraries/lib.jar", SHARED_LIB);
        fixture.write("alpha/client/mods/core.jar", b"core mod");
        fixture.write("alpha/client/mods/minimap.jar", b"minimap mod");
        fixture.write("alpha/client/config/options.txt", b"fov=70");
        fixture.write("alpha/client/natives/windows/lwjgl.dll", b"windows natives");
        fixture.write("beta/profile.toml", BETA_TOML.as_bytes());
        fixture.write("beta/client/libraries/lib.jar", SHARED_LIB);
        fixture.write("beta/client/config/beta.txt", b"beta only");
        fixture.write("runtimes/java17-linux-x86_64/bin/java", b"#!java17");
        fixture.write("runtimes/java17-linux-x86_64/lib/modules", b"java modules");
        fixture.write("runtimes/java17-windows-x86_64/bin/java", b"java17 windows");
        fixture.write("runtimes/zulu17-windows-x86_64/bin/java", b"zulu17 windows");
        #[cfg(unix)]
        fixture.set_mode("runtimes/java17-linux-x86_64/bin/java", 0o755);
        fixture
    }

    pub fn path(&self, rel: &str) -> PathBuf {
        let mut out = self.repo.clone();
        out.extend(rel.split('/'));
        out
    }

    pub fn write(&self, rel: &str, content: &[u8]) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    #[cfg(unix)]
    pub fn set_mode(&self, rel: &str, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(self.path(rel), fs::Permissions::from_mode(mode)).unwrap();
    }

    pub fn store(&self) -> Arc<dyn ObjectStore> {
        fs::create_dir_all(&self.storage).unwrap();
        Arc::new(LocalFileSystem::new_with_prefix(&self.storage).unwrap())
    }

    pub fn options(&self) -> PublishOptions {
        PublishOptions::new(self.repo.clone(), key())
    }

    pub async fn publish(&self) -> PublishReport {
        publish(self.store(), &self.options()).await.unwrap()
    }

    /// Every stored object file: (key relative to storage, bytes).
    pub fn objects(&self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        collect(&self.storage.join("objects"), &self.storage, &mut out);
        out
    }

    pub fn object_path(&self, key: &str) -> PathBuf {
        self.storage.join(key)
    }

    pub fn ref_bytes(&self, id: &str) -> Vec<u8> {
        fs::read(self.storage.join(profile_ref_key(&profile_id(id)))).unwrap()
    }

    pub fn signed_ref(&self, id: &str) -> SignedRef {
        SignedRef::from_json(&self.ref_bytes(id)).unwrap()
    }

    /// The manifest bytes the profile's ref points to.
    pub fn manifest_bytes(&self, id: &str) -> Vec<u8> {
        let signed = self.signed_ref(id);
        fs::read(self.storage.join(object_key(&signed.hash))).unwrap()
    }

    pub fn manifest(&self, id: &str) -> Manifest {
        Manifest::from_json(&self.manifest_bytes(id)).unwrap()
    }
}

fn collect(dir: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, root, out);
        } else {
            let key = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            out.push((key, fs::read(&path).unwrap()));
        }
    }
}

pub fn profile_id(id: &str) -> ProfileId {
    ProfileId::new(id).unwrap()
}

pub fn key() -> SecretKey {
    SecretKey::from_base64("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=").unwrap()
}
