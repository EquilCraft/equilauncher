//! Reading the client repository: profiles, files, categories, hashes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::{fs, io};

use equil_format::contacts::Contacts;
use equil_format::hash::{Blake3Hash, hash_file};
use equil_format::manifest::{AssetsRef, Category, FileEntry, FileRoot, Manifest, ModGroup};
use equil_format::paths::{ProfileId, RelPath};
use equil_format::platform::{Platform, PlatformFilter};
use equil_format::profile::{ProfileFile, ProfilePlatform};
use rayon::prelude::*;
use walkdir::WalkDir;

use super::PublishError;
use super::config;
use super::upload::{Source, Upload};

const PROFILE_FILE: &str = "profile.toml";
const CLIENT_DIR: &str = "client";

/// A profile with its hashed files; the manifest is built from it once the
/// sequence is known.
pub(crate) struct ProfileBuild {
    pub id: ProfileId,
    profile: ProfileFile,
    files: Vec<FileEntry>,
    contacts: Contacts,
}

impl ProfileBuild {
    /// The Minecraft version the profile names; its assets are published.
    pub fn minecraft_version(&self) -> Option<&str> {
        self.profile.minecraft_version.as_deref()
    }

    /// The ref goes under `test/`.
    pub fn test(&self) -> bool {
        self.profile.test
    }

    pub fn manifest(&self, sequence: u64, assets: Option<AssetsRef>) -> Manifest {
        let mut manifest = Manifest::new(self.id.clone(), sequence, self.profile.launch());
        manifest.minecraft_version = self.profile.minecraft_version.clone();
        manifest.strict = self.profile.strict.clone();
        manifest.linked = self.profile.linked.clone();
        manifest.mod_groups = self
            .profile
            .mod_groups
            .iter()
            .map(|g| ModGroup {
                id: g.id.clone(),
                name: g.name.clone(),
                description: g.description.clone(),
                enabled: g.enabled,
            })
            .collect();
        manifest.contacts = self.contacts.clone();
        manifest.assets = assets;
        manifest.files = self.files.clone();
        manifest
    }
}

pub(crate) struct Scanned {
    pub profiles: Vec<ProfileBuild>,
    /// One upload per distinct file content.
    pub objects: Vec<Upload>,
}

fn filter_of(section: &ProfilePlatform) -> PlatformFilter {
    PlatformFilter {
        os: section.os,
        arch: section.arch,
    }
}

fn push_unique(filters: &mut Vec<PlatformFilter>, filter: PlatformFilter) {
    if !filters.contains(&filter) {
        filters.push(filter);
    }
}

/// A file found on disk, before hashing.
struct Found {
    root: FileRoot,
    path: RelPath,
    abs: PathBuf,
    category: Category,
    platforms: Vec<PlatformFilter>,
    group: Option<String>,
    executable: bool,
}

struct LoadedProfile {
    id: ProfileId,
    dir: PathBuf,
    profile: ProfileFile,
}

/// Reads every profile of the repository and hashes every file.
pub(crate) fn scan(repo: &Path) -> Result<Scanned, PublishError> {
    let config = config::load(repo)?;
    let ids = discover(repo)?;
    if ids.is_empty() {
        return Err(PublishError::NoProfiles(repo.to_owned()));
    }
    let client_dirs = ids
        .iter()
        .map(|(id, _)| rel_path(&format!("{id}/{CLIENT_DIR}"), repo))
        .collect::<Result<Vec<_>, _>>()?;

    let mut found = Vec::with_capacity(ids.len());
    for (id, dir) in ids {
        let profile = load_profile(&id, &dir)?;
        let loaded = LoadedProfile { id, dir, profile };
        let files = find_files(repo, &loaded, &client_dirs)?;
        found.push((loaded, files));
    }

    let hashes = hash_all(
        found
            .iter()
            .flat_map(|(_, files)| files.iter().map(|f| f.abs.clone()))
            .collect(),
    )?;

    let mut objects: BTreeMap<Blake3Hash, Upload> = BTreeMap::new();
    let mut profiles = Vec::with_capacity(found.len());
    for (loaded, files) in found {
        let mut entries = Vec::with_capacity(files.len());
        for file in files {
            // Every found path was hashed above.
            let Some(&(hash, size)) = hashes.get(&file.abs) else {
                return Err(PublishError::BadPath {
                    path: file.abs,
                    reason: "file was not hashed".to_owned(),
                });
            };
            objects.entry(hash).or_insert_with(|| Upload {
                hash,
                size,
                source: Source::File(file.abs.clone()),
            });
            entries.push(FileEntry {
                root: file.root,
                path: file.path,
                hash,
                size,
                category: file.category,
                platforms: file.platforms,
                group: file.group,
                executable: file.executable,
            });
        }
        entries.sort_by(|a, b| root_order(a.root, &a.path).cmp(&root_order(b.root, &b.path)));
        profiles.push(ProfileBuild {
            id: loaded.id,
            profile: loaded.profile,
            files: entries,
            contacts: config.contacts.clone(),
        });
    }
    Ok(Scanned {
        profiles,
        objects: objects.into_values().collect(),
    })
}

fn root_order(root: FileRoot, path: &RelPath) -> (bool, &RelPath) {
    (matches!(root, FileRoot::Java), path)
}

/// Directories `<repo>/<id>/` that hold a `profile.toml`, sorted by name.
fn discover(repo: &Path) -> Result<Vec<(ProfileId, PathBuf)>, PublishError> {
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| PublishError::Io { path, source }
    };
    let mut found = Vec::new();
    for entry in fs::read_dir(repo).map_err(io(repo))? {
        let entry = entry.map_err(io(repo))?;
        let dir = entry.path();
        let profile_file = dir.join(PROFILE_FILE);
        if !profile_file.is_file() {
            continue;
        }
        let kind = entry.file_type().map_err(io(&dir))?;
        if kind.is_symlink() {
            return Err(PublishError::Symlink(dir));
        }
        let meta = fs::symlink_metadata(&profile_file).map_err(io(&profile_file))?;
        if meta.file_type().is_symlink() {
            return Err(PublishError::Symlink(profile_file));
        }
        let name = entry.file_name();
        let name = name.to_str().ok_or_else(|| PublishError::BadPath {
            path: dir.clone(),
            reason: "the profile directory name is not UTF-8".to_owned(),
        })?;
        let id = ProfileId::new(name).map_err(|e| PublishError::Profile {
            dir: name.to_owned(),
            reason: e.to_string(),
        })?;
        found.push((id, dir));
    }
    found.sort();
    // Report the first colliding pair in sorted order.
    let mut seen: HashMap<String, &ProfileId> = HashMap::new();
    let mut collision: Option<(ProfileId, ProfileId)> = None;
    for (id, _) in &found {
        if let Some(first) = seen.insert(id.folded(), id) {
            let pair = (first.clone(), id.clone());
            if collision.as_ref().is_none_or(|c| &pair < c) {
                collision = Some(pair);
            }
        }
    }
    if let Some((first, second)) = collision {
        return Err(PublishError::ProfileIdCollision { first, second });
    }
    Ok(found)
}

fn load_profile(id: &ProfileId, dir: &Path) -> Result<ProfileFile, PublishError> {
    let path = dir.join(PROFILE_FILE);
    let text = fs::read_to_string(&path).map_err(|source| PublishError::Io {
        path: path.clone(),
        source,
    })?;
    let profile = ProfileFile::from_toml(&text).map_err(|e| PublishError::Profile {
        dir: id.to_string(),
        reason: e.to_string(),
    })?;
    // Without a top-level `java` there is no executable to run.
    if profile.java.is_none() && profile.platforms.iter().any(|p| p.java.is_some()) {
        return Err(PublishError::Profile {
            dir: id.to_string(),
            reason: "a `[platforms.java]` section needs a top-level `[java]` \
                     with the executable"
                .to_owned(),
        });
    }
    Ok(profile)
}

/// The client files and the Java files of one profile.
fn find_files(
    repo: &Path,
    loaded: &LoadedProfile,
    client_dirs: &[RelPath],
) -> Result<Vec<Found>, PublishError> {
    let LoadedProfile { id, dir, profile } = loaded;
    let mut out = Vec::new();

    let client_root = dir.join(CLIENT_DIR);
    if client_root.symlink_metadata().is_ok() {
        for abs in walk_files(&client_root)? {
            let path = rel_path_of(&abs, &client_root)?;
            let (category, platforms, group) = classify_client(id, profile, &path)?;
            out.push(Found {
                root: FileRoot::Client,
                executable: is_executable(&abs)?,
                path,
                abs,
                category,
                platforms,
                group,
            });
        }
    }

    // One Java runtime directory per platform: the edition of the profile for
    // that platform plus the platform. Directories the admin did not provide
    // are skipped; their platforms simply have no Java.
    let launch = profile.launch();
    for platform in Platform::ALL {
        let Some(java) = launch.for_platform(platform).java else {
            continue;
        };
        let java_dir = java.dir;
        if let Some(client) = client_dirs
            .iter()
            .find(|c| java_dir.starts_with(c) || c.starts_with(&java_dir))
        {
            return Err(PublishError::JavaDirInClient {
                profile: id.clone(),
                dir: java_dir.to_string(),
                client: client.to_string(),
            });
        }
        let abs_dir = java_dir.to_path(repo);
        match fs::symlink_metadata(&abs_dir) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(PublishError::Symlink(abs_dir));
            }
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(PublishError::BadPath {
                    path: abs_dir,
                    reason: "the Java runtime is not a directory".to_owned(),
                });
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                tracing::debug!(profile = %id, %platform, dir = %java_dir, "no Java runtime");
                continue;
            }
            Err(source) => {
                return Err(PublishError::Io {
                    path: abs_dir,
                    source,
                });
            }
        }
        tracing::info!(profile = %id, %platform, dir = %java_dir, "publishing the Java runtime");
        for abs in walk_files(&abs_dir)? {
            out.push(Found {
                root: FileRoot::Java,
                executable: is_executable(&abs)?,
                path: rel_path_of(&abs, repo)?,
                abs,
                // The Java directory is always strict.
                category: Category::Strict,
                platforms: vec![PlatformFilter {
                    os: platform.os,
                    arch: Some(platform.arch),
                }],
                group: None,
            });
        }
    }
    Ok(out)
}

/// Category, platform filters and mod group of a client file.
fn classify_client(
    id: &ProfileId,
    profile: &ProfileFile,
    path: &RelPath,
) -> Result<(Category, Vec<PlatformFilter>, Option<String>), PublishError> {
    let category = if profile.strict.iter().any(|s| path.starts_with(s)) {
        Category::Strict
    } else {
        Category::Once
    };

    let mut platforms = Vec::new();
    for section in &profile.platforms {
        let owned = section
            .files
            .iter()
            .chain(section.natives_dir.as_ref())
            .any(|p| path.starts_with(p));
        if owned {
            push_unique(&mut platforms, filter_of(section));
        }
    }

    let mut group: Option<&str> = None;
    for g in &profile.mod_groups {
        if !g.files.iter().any(|p| path.starts_with(p)) {
            continue;
        }
        match group {
            Some(first) if first != g.id => {
                return Err(PublishError::FileInTwoGroups {
                    profile: id.clone(),
                    path: path.to_string(),
                    first: first.to_owned(),
                    second: g.id.clone(),
                });
            }
            _ => group = Some(&g.id),
        }
    }
    Ok((category, platforms, group.map(str::to_owned)))
}

/// Regular files under `root`, in name order. Links and special files are
/// errors: they would publish something other than what the admin sees.
fn walk_files(root: &Path) -> Result<Vec<PathBuf>, PublishError> {
    let meta = fs::symlink_metadata(root).map_err(|source| PublishError::Io {
        path: root.to_owned(),
        source,
    })?;
    if meta.file_type().is_symlink() {
        return Err(PublishError::Symlink(root.to_owned()));
    }
    let mut files = Vec::new();
    let walker = WalkDir::new(root)
        .follow_links(false)
        .follow_root_links(false)
        .sort_by_file_name();
    for entry in walker {
        let entry = entry.map_err(|source| PublishError::Walk {
            path: root.to_owned(),
            source,
        })?;
        let kind = entry.file_type();
        if kind.is_symlink() {
            return Err(PublishError::Symlink(entry.into_path()));
        } else if kind.is_file() {
            files.push(entry.into_path());
        } else if !kind.is_dir() {
            return Err(PublishError::SpecialFile(entry.into_path()));
        }
    }
    Ok(files)
}

fn rel_path_of(abs: &Path, base: &Path) -> Result<RelPath, PublishError> {
    let bad = |reason: String| PublishError::BadPath {
        path: abs.to_owned(),
        reason,
    };
    let rel = abs
        .strip_prefix(base)
        .map_err(|_| bad(format!("is not inside {}", base.display())))?;
    let parts = rel
        .components()
        .map(|c| {
            c.as_os_str()
                .to_str()
                .ok_or_else(|| bad("the path is not UTF-8".to_owned()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    rel_path(&parts.join("/"), abs)
}

fn rel_path(text: &str, context: &Path) -> Result<RelPath, PublishError> {
    RelPath::new(text).map_err(|e| PublishError::BadPath {
        path: context.to_owned(),
        reason: e.to_string(),
    })
}

#[cfg(unix)]
fn is_executable(path: &Path) -> Result<bool, PublishError> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::symlink_metadata(path).map_err(|source| PublishError::Io {
        path: path.to_owned(),
        source,
    })?;
    Ok(meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(_path: &Path) -> Result<bool, PublishError> {
    Ok(false)
}

/// Hashes each distinct path once, in parallel.
fn hash_all(paths: BTreeSet<PathBuf>) -> Result<HashMap<PathBuf, (Blake3Hash, u64)>, PublishError> {
    paths
        .into_par_iter()
        .map(|path| match hash_file(&path) {
            Ok(hashed) => Ok((path, hashed)),
            Err(source) => Err(PublishError::Io { path, source }),
        })
        .collect()
}
