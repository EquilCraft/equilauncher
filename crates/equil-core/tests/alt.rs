//! Alt copies: content, links, removal that never follows a link, leftovers.
// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

#[cfg(unix)]
use equil_core::alt::remove_tree_no_follow;
use equil_core::alt::{AltWarning, cleanup_leftovers, create, create_with, links_supported};
use equil_core::data_dir::Layout;
use equil_format::manifest::Linked;
use equil_format::paths::{ProfileId, RelPath};
use tempfile::TempDir;

struct Fixture {
    _dir: TempDir,
    layout: Layout,
    id: ProfileId,
    real: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let layout = Layout::new(dir.path());
        let id = ProfileId::new("main").unwrap();
        let real = layout.clients(&id);
        let fixture = Self {
            _dir: dir,
            layout,
            id,
            real,
        };
        fixture.write("libraries/lib.jar", b"library");
        fixture.write("libraries/deep/er/x.bin", b"deeper");
        fixture.write("config/options.txt", b"fov=70");
        fixture.write("config/sub/a.cfg", b"a");
        fixture.write("run.sh", b"#!/bin/sh\n");
        fixture.write("options.txt", b"top");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(
                fixture.real.join("run.sh"),
                fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        fixture
    }

    fn write(&self, rel: &str, content: &[u8]) {
        let path = self.real.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn dirs(&self, names: &[&str]) -> Linked {
        Linked::Dirs(names.iter().map(|n| RelPath::new(*n).unwrap()).collect())
    }

    fn alt_entries(&self) -> Vec<String> {
        let Ok(read) = fs::read_dir(self.layout.alts()) else {
            return Vec::new();
        };
        let mut names: Vec<_> = read
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

/// Every file under `dir` (links followed) as relative path and content.
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in walkdir::WalkDir::new(dir).follow_links(true) {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let rel = entry.path().strip_prefix(dir).unwrap();
            out.push((
                rel.to_string_lossy().replace('\\', "/"),
                fs::read(entry.path()).unwrap(),
            ));
        }
    }
    out.sort();
    out
}

#[test]
fn the_copy_has_the_content_of_the_real_client() {
    let f = Fixture::new();
    let alt = create(&f.layout, &f.id, &f.real, &f.dirs(&["config"])).unwrap();
    assert!(alt.owned);
    assert!(alt.dir.starts_with(f.layout.alts()));
    assert!(
        alt.dir
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("main-")
    );
    assert_eq!(snapshot(&alt.dir), snapshot(&f.real));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(alt.dir.join("run.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "the executable bit is kept");
    }
    // Not a link: a change in the copy does not reach the real client.
    fs::write(alt.dir.join("libraries/lib.jar"), b"changed").unwrap();
    assert_eq!(
        fs::read(f.real.join("libraries/lib.jar")).unwrap(),
        b"library"
    );
    alt.remove().unwrap();
}

#[cfg(unix)]
#[test]
fn a_linked_folder_is_a_link_and_writes_reach_the_real_client() {
    let f = Fixture::new();
    assert!(links_supported(&f.layout.alts()));
    let alt = create(&f.layout, &f.id, &f.real, &f.dirs(&["config"])).unwrap();
    assert!(alt.warnings.is_empty());
    let link = alt.dir.join("config");
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );

    fs::write(link.join("new.cfg"), b"from the alt").unwrap();
    assert_eq!(
        fs::read(f.real.join("config/new.cfg")).unwrap(),
        b"from the alt"
    );
    alt.remove().unwrap();
}

#[test]
fn a_missing_linked_folder_is_created_in_the_real_client() {
    let f = Fixture::new();
    let alt = create(&f.layout, &f.id, &f.real, &f.dirs(&["saves"])).unwrap();
    assert!(f.real.join("saves").is_dir());
    assert!(alt.dir.join("saves").exists());
    alt.remove().unwrap();
    assert!(f.real.join("saves").is_dir());
}

#[test]
fn linking_everything_creates_nothing() {
    let f = Fixture::new();
    let before = snapshot(&f.real);
    let alt = create(&f.layout, &f.id, &f.real, &Linked::All).unwrap();
    assert!(!alt.owned);
    assert_eq!(alt.dir, f.real);
    assert!(alt.warnings.is_empty());
    assert!(!f.layout.alts().exists());
    alt.remove().unwrap();
    assert_eq!(snapshot(&f.real), before);
}

#[test]
fn without_link_support_linked_folders_are_copied_with_a_warning() {
    let f = Fixture::new();
    let alt = create_with(&f.layout, &f.id, &f.real, &f.dirs(&["config"]), false).unwrap();
    assert_eq!(alt.warnings, [AltWarning::LinksUnsupported]);
    let config = alt.dir.join("config");
    assert!(
        !fs::symlink_metadata(&config)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read(config.join("options.txt")).unwrap(), b"fov=70");
    assert_eq!(fs::read(config.join("sub/a.cfg")).unwrap(), b"a");

    fs::write(config.join("options.txt"), b"changed").unwrap();
    assert_eq!(
        fs::read(f.real.join("config/options.txt")).unwrap(),
        b"fov=70"
    );
    alt.remove().unwrap();
}

#[cfg(unix)]
#[test]
fn removing_the_copy_keeps_linked_folders_and_what_links_point_to() {
    use std::os::unix::fs::symlink;

    let f = Fixture::new();
    // A directory outside the client that links inside the client point to.
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("precious.txt"), b"keep").unwrap();
    // A link nested in the linked folder, and one in a copied folder.
    symlink(outside.path(), f.real.join("config/nested-link")).unwrap();
    symlink(outside.path(), f.real.join("libraries/other-link")).unwrap();

    let before = snapshot(&f.real);
    let alt = create(&f.layout, &f.id, &f.real, &f.dirs(&["config"])).unwrap();
    // The link in the copied folder is recreated as a link.
    assert!(
        fs::symlink_metadata(alt.dir.join("libraries/other-link"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    let dir = alt.dir.clone();
    alt.remove().unwrap();

    assert!(!dir.exists());
    assert_eq!(f.alt_entries(), Vec::<String>::new());
    assert_eq!(snapshot(&f.real), before);
    assert_eq!(
        fs::read(outside.path().join("precious.txt")).unwrap(),
        b"keep"
    );
    assert!(
        fs::symlink_metadata(f.real.join("config/nested-link"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[cfg(unix)]
#[test]
fn remove_tree_no_follow_removes_a_top_level_link_as_a_link() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("f"), b"x").unwrap();
    let link = dir.path().join("link");
    symlink(&target, &link).unwrap();

    remove_tree_no_follow(&link).unwrap();
    assert!(fs::symlink_metadata(&link).is_err());
    assert_eq!(fs::read(target.join("f")).unwrap(), b"x");
    // A missing path is fine.
    remove_tree_no_follow(&link).unwrap();
}

#[test]
fn cleanup_removes_unlocked_leftovers_and_keeps_copies_in_use() {
    let f = Fixture::new();
    let in_use = create(&f.layout, &f.id, &f.real, &f.dirs(&["config"])).unwrap();

    let alts = f.layout.alts();
    // A leftover: a copy and its lock file that nobody holds.
    fs::create_dir_all(alts.join("main-dead/libraries")).unwrap();
    fs::write(alts.join("main-dead/libraries/lib.jar"), b"x").unwrap();
    fs::write(alts.join("main-dead.lock"), b"").unwrap();
    // A directory without any lock file.
    fs::create_dir_all(alts.join("main-orphan/mods")).unwrap();

    assert_eq!(cleanup_leftovers(&f.layout).unwrap(), 2);
    assert!(!alts.join("main-dead").exists());
    assert!(!alts.join("main-dead.lock").exists());
    assert!(!alts.join("main-orphan").exists());
    assert!(in_use.dir.is_dir());
    assert_eq!(f.alt_entries().len(), 2, "{:?}", f.alt_entries());

    in_use.remove().unwrap();
    assert_eq!(f.alt_entries(), Vec::<String>::new());
    assert_eq!(cleanup_leftovers(&f.layout).unwrap(), 0);
}

#[cfg(unix)]
#[test]
fn cleanup_does_not_follow_links_in_a_leftover() {
    use std::os::unix::fs::symlink;

    let f = Fixture::new();
    let alts = f.layout.alts();
    fs::create_dir_all(alts.join("main-dead")).unwrap();
    symlink(f.real.join("config"), alts.join("main-dead/config")).unwrap();
    fs::write(alts.join("main-dead.lock"), b"").unwrap();

    assert_eq!(cleanup_leftovers(&f.layout).unwrap(), 1);
    assert_eq!(
        fs::read(f.real.join("config/options.txt")).unwrap(),
        b"fov=70"
    );
}

#[test]
fn cleanup_without_an_alts_directory_does_nothing() {
    let f = Fixture::new();
    assert_eq!(cleanup_leftovers(&f.layout).unwrap(), 0);
}

#[test]
fn the_link_probe_leaves_nothing_behind() {
    let dir = tempfile::tempdir().unwrap();
    let _ = links_supported(dir.path());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
