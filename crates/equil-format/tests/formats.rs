// Tests unwrap on purpose: a failure is the assertion.
#![allow(clippy::unwrap_used)]

use equil_format::assets::{AssetList, AssetObject, MojangIndex};
use equil_format::contacts::Contacts;
use equil_format::hash::{Blake3Hash, hash_bytes};
use equil_format::install::{InstallRecord, PrestarterLocation};
use equil_format::manifest::{
    AssetsRef, Category, FileEntry, FileRoot, JavaRef, Launch, Linked, Manifest, ModGroup,
    ObjectRef, PlatformJava, PlatformLaunch, runtime_dir,
};
use equil_format::paths::{ProfileId, RelPath};
use equil_format::platform::{Arch, Os, Platform, PlatformFilter};
use equil_format::profile::ProfileFile;
use equil_format::release::{Artifact, ArtifactKind, ReleaseError, ReleaseManifest};
use equil_format::sign::{PublicKey, SecretKey, SignError};
use equil_format::signed_ref::{SignedRef, VerifyError, verify_object};
use equil_format::storage::{
    RELEASE_REF_KEY, object_key, profile_ref_key, ref_key, test_profile_ref_key,
};
use equil_format::{FORMAT_VERSION, FormatError};

const FIXTURE: &str = include_str!("fixtures/profile.toml");

const LINUX_X64: Platform = Platform {
    os: Os::Linux,
    arch: Arch::X86_64,
};
const WINDOWS_X64: Platform = Platform {
    os: Os::Windows,
    arch: Arch::X86_64,
};
const MAC_ARM: Platform = Platform {
    os: Os::Macos,
    arch: Arch::Arm64,
};

fn rel(s: &str) -> RelPath {
    RelPath::new(s).unwrap()
}

fn id(s: &str) -> ProfileId {
    ProfileId::new(s).unwrap()
}

fn key() -> SecretKey {
    SecretKey::from_base64("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=").unwrap()
}

fn json_text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

/// Replaces `"format":1` by `"format":2` in the compact JSON.
fn with_format_2(bytes: &[u8]) -> Vec<u8> {
    json_text(bytes.to_vec())
        .replacen("\"format\":1", "\"format\":2", 1)
        .into_bytes()
}

fn object(data: &[u8]) -> ObjectRef {
    ObjectRef {
        hash: hash_bytes(data),
        size: data.len() as u64,
    }
}

fn sample_manifest() -> Manifest {
    let mut m = Manifest::new(
        id("survival"),
        7,
        Launch {
            main_class: "net.minecraft.client.main.Main".into(),
            classpath: vec![rel("libraries/a.jar"), rel("client.jar")],
            module_path: vec![],
            jvm_args: vec!["-Xss1M".into()],
            game_args: vec!["--username".into(), "${username}".into()],
            natives_dir: Some(rel("natives")),
            working_dir: None,
            auth_jvm_arg: Some("-Dauth.url=${auth_url}".into()),
            java: Some(JavaRef {
                dir: rel("runtimes/java17-linux"),
                executable: rel("bin/java"),
            }),
            platforms: vec![PlatformLaunch {
                os: Os::Windows,
                arch: None,
                java: None,
                natives_dir: Some(rel("natives/windows")),
                classpath: vec![rel("libraries/win.jar")],
                module_path: vec![],
                jvm_args: vec![],
                game_args: vec![],
            }],
        },
    );
    m.minecraft_version = Some("1.20.1".into());
    m.strict = vec![rel("mods")];
    m.mod_groups = vec![
        ModGroup {
            id: "minimap".into(),
            name: "Minimap".into(),
            description: Some("A minimap".into()),
            enabled: true,
        },
        ModGroup {
            id: "shaders".into(),
            name: "Shaders".into(),
            description: None,
            enabled: false,
        },
    ];
    m.assets = Some(AssetsRef {
        index_id: "5".into(),
        list: object(b"asset list"),
    });
    m.files = vec![
        FileEntry {
            root: FileRoot::Client,
            path: rel("mods/a.jar"),
            hash: hash_bytes(b"a"),
            size: 1,
            category: Category::Strict,
            platforms: vec![],
            group: None,
            executable: false,
        },
        FileEntry {
            root: FileRoot::Client,
            path: rel("natives/windows/lwjgl.dll"),
            hash: hash_bytes(b"dll"),
            size: 3,
            category: Category::Once,
            platforms: vec![PlatformFilter {
                os: Os::Windows,
                arch: Some(Arch::X86_64),
            }],
            group: Some("minimap".into()),
            executable: false,
        },
        FileEntry {
            root: FileRoot::Java,
            path: rel("runtimes/java17-linux/bin/java"),
            hash: hash_bytes(b"java"),
            size: 4,
            category: Category::Strict,
            platforms: vec![PlatformFilter {
                os: Os::Linux,
                arch: None,
            }],
            group: None,
            executable: true,
        },
    ];
    m
}

fn sample_assets() -> AssetList {
    AssetList::new(
        "5".into(),
        object(b"index"),
        vec![
            AssetObject {
                sha1: "bdf48ef6b5d0d23bbb02e17d04865216179f510a".into(),
                hash: hash_bytes(b"one"),
                size: 3,
            },
            AssetObject {
                sha1: "5ff04807c356f1beed0b86ccf659b44b9983e3fa".into(),
                hash: hash_bytes(b"two"),
                size: 3,
            },
        ],
    )
}

fn sample_release() -> ReleaseManifest {
    let artifact = |kind, os, arch, file_name: &str, data: &[u8]| Artifact {
        kind,
        os,
        arch,
        file_name: file_name.into(),
        hash: hash_bytes(data),
        size: data.len() as u64,
    };
    ReleaseManifest::new(
        42,
        3,
        vec![
            artifact(
                ArtifactKind::Launcher,
                Os::Linux,
                Arch::X86_64,
                "launcher",
                b"l",
            ),
            artifact(
                ArtifactKind::LauncherAppimage,
                Os::Linux,
                Arch::X86_64,
                "launcher.AppImage",
                b"la",
            ),
            artifact(
                ArtifactKind::Prestarter,
                Os::Windows,
                Arch::Arm64,
                "prestarter.exe",
                b"p",
            ),
            artifact(
                ArtifactKind::PrestarterAppimage,
                Os::Linux,
                Arch::Arm64,
                "prestarter.AppImage",
                b"pa",
            ),
        ],
    )
}

// ---------------------------------------------------------------- manifest

#[test]
fn manifest_round_trip_and_golden() {
    let m = sample_manifest();
    let bytes = m.to_json();
    assert_eq!(Manifest::from_json(&bytes).unwrap(), m);
    insta::assert_snapshot!("manifest", json_text(bytes));
}

#[test]
fn manifest_rejects_format_2() {
    let bytes = with_format_2(&sample_manifest().to_json());
    assert!(matches!(
        Manifest::from_json(&bytes),
        Err(FormatError::UnsupportedFormat(2))
    ));
}

#[test]
fn format_is_checked_before_the_rest() {
    let err = Manifest::from_json(br#"{"format":2,"something":"new"}"#).unwrap_err();
    assert!(matches!(err, FormatError::UnsupportedFormat(2)));
    assert!(matches!(
        Manifest::from_json(br#"{"profile":"x"}"#),
        Err(FormatError::Json(_))
    ));
}

#[test]
fn manifest_json_ignores_unknown_fields() {
    let json = r#"{"format":1,"profile":"p","sequence":1,"future":true,
        "launch":{"main_class":"M","extra":[1]},"linked":["config"]}"#;
    let m = Manifest::from_json(json.as_bytes()).unwrap();
    assert_eq!(m.launch.main_class, "M");
}

#[test]
fn manifest_omits_empty_and_default_values() {
    let m = Manifest::new(
        id("p"),
        1,
        Launch {
            main_class: "M".into(),
            classpath: vec![],
            module_path: vec![],
            jvm_args: vec![],
            game_args: vec![],
            natives_dir: None,
            working_dir: None,
            auth_jvm_arg: None,
            java: None,
            platforms: vec![],
        },
    );
    assert_eq!(
        json_text(m.to_json()),
        r#"{"format":1,"profile":"p","sequence":1,"launch":{"main_class":"M"},"linked":["config"]}"#
    );
}

#[test]
fn linked_defaults_to_config_and_empty_survives() {
    let base = |linked: &str| {
        format!(
            r#"{{"format":1,"profile":"p","sequence":1,"launch":{{"main_class":"M"}}{linked}}}"#
        )
    };

    let absent = Manifest::from_json(base("").as_bytes()).unwrap();
    assert_eq!(absent.linked, Linked::Dirs(vec![rel("config")]));
    assert_eq!(absent.linked, Linked::default());

    let empty = Manifest::from_json(base(r#","linked":[]"#).as_bytes()).unwrap();
    assert_eq!(empty.linked, Linked::Dirs(vec![]));
    let again = empty.to_json();
    assert!(json_text(again.clone()).contains(r#""linked":[]"#));
    assert_eq!(
        Manifest::from_json(&again).unwrap().linked,
        Linked::Dirs(vec![])
    );

    let all = Manifest::from_json(base(r#","linked":["*"]"#).as_bytes()).unwrap();
    assert_eq!(all.linked, Linked::All);
    assert!(json_text(all.to_json()).contains(r#""linked":["*"]"#));

    let mixed = base(r#","linked":["*","config"]"#);
    assert!(Manifest::from_json(mixed.as_bytes()).is_err());
    let bad_path = base(r#","linked":["../x"]"#);
    assert!(Manifest::from_json(bad_path.as_bytes()).is_err());
}

#[test]
fn manifest_rejects_bad_paths_and_ids() {
    let json = r#"{"format":1,"profile":"p","sequence":1,
        "launch":{"main_class":"M","classpath":["../evil.jar"]}}"#;
    assert!(Manifest::from_json(json.as_bytes()).is_err());
    let json = r#"{"format":1,"profile":"a/b","sequence":1,"launch":{"main_class":"M"}}"#;
    assert!(Manifest::from_json(json.as_bytes()).is_err());
}

fn layered_launch() -> Launch {
    let java = |dir: &str| PlatformJava { dir: rel(dir) };
    let section = |os, arch, tag: &str| PlatformLaunch {
        os,
        arch,
        java: None,
        natives_dir: None,
        classpath: vec![rel(&format!("cp-{tag}.jar"))],
        module_path: vec![rel(&format!("mp-{tag}.jar"))],
        jvm_args: vec![format!("-Dtag={tag}")],
        game_args: vec![format!("--tag={tag}")],
    };
    let mut windows = section(Os::Windows, None, "win");
    windows.java = Some(java("java-win"));
    windows.natives_dir = Some(rel("natives-win"));
    let mut linux_any = section(Os::Linux, None, "linux");
    linux_any.java = Some(java("java-linux"));
    let mut linux_arm = section(Os::Linux, Some(Arch::Arm64), "linux-arm");
    linux_arm.java = Some(java("java-linux-arm"));
    let mut linux_x64 = section(Os::Linux, Some(Arch::X86_64), "linux-x64");
    linux_x64.natives_dir = Some(rel("natives-linux-x64"));
    Launch {
        main_class: "M".into(),
        classpath: vec![rel("base.jar")],
        module_path: vec![rel("base-mp.jar")],
        jvm_args: vec!["-Dbase=1".into()],
        game_args: vec!["--base".into()],
        natives_dir: Some(rel("natives")),
        working_dir: Some(rel(".minecraft")),
        auth_jvm_arg: Some("-Dauth=${auth_url}".into()),
        java: Some(JavaRef {
            dir: rel("java-default"),
            executable: rel("bin/java"),
        }),
        platforms: vec![windows, linux_any, linux_x64, linux_arm],
    }
}

#[test]
fn for_platform_overrides_and_appends_in_order() {
    let launch = layered_launch();

    let linux = launch.for_platform(LINUX_X64);
    assert_eq!(
        linux.java.as_ref().unwrap().dir,
        rel("java-linux-linux-x86_64")
    );
    assert_eq!(linux.java.as_ref().unwrap().executable, rel("bin/java"));
    assert_eq!(linux.natives_dir, Some(rel("natives-linux-x64")));
    assert_eq!(
        linux.classpath,
        [
            rel("base.jar"),
            rel("cp-linux.jar"),
            rel("cp-linux-x64.jar")
        ]
    );
    assert_eq!(linux.module_path.len(), 3);
    assert_eq!(
        linux.jvm_args,
        ["-Dbase=1", "-Dtag=linux", "-Dtag=linux-x64"]
    );
    assert_eq!(
        linux.game_args,
        ["--base", "--tag=linux", "--tag=linux-x64"]
    );
    assert_eq!(linux.main_class, "M");
    assert_eq!(linux.working_dir, Some(rel(".minecraft")));
    assert_eq!(linux.auth_jvm_arg.as_deref(), Some("-Dauth=${auth_url}"));

    let win = launch.for_platform(WINDOWS_X64);
    assert_eq!(
        win.java.as_ref().unwrap().dir,
        rel("java-win-windows-x86_64")
    );
    assert_eq!(win.natives_dir, Some(rel("natives-win")));
    assert_eq!(win.classpath, [rel("base.jar"), rel("cp-win.jar")]);

    // No section matches: the defaults stay untouched.
    let mac = launch.for_platform(MAC_ARM);
    assert_eq!(
        mac.java.as_ref().unwrap().dir,
        rel("java-default-macos-arm64")
    );
    assert_eq!(mac.natives_dir, Some(rel("natives")));
    assert_eq!(mac.classpath, [rel("base.jar")]);
    assert_eq!(mac.jvm_args, ["-Dbase=1"]);
}

#[test]
fn runtime_dir_appends_the_platform_to_the_last_component() {
    assert_eq!(
        runtime_dir(&rel("java17"), LINUX_X64),
        rel("java17-linux-x86_64")
    );
    assert_eq!(
        runtime_dir(&rel("runtimes/graalvm-25"), MAC_ARM),
        rel("runtimes/graalvm-25-macos-arm64")
    );
}

#[test]
fn for_platform_arch_section_after_os_section_wins() {
    let launch = layered_launch();
    // `linux` sets java-linux, then `linux`+arm64 sets java-linux-arm.
    let arm = launch.for_platform(Platform {
        os: Os::Linux,
        arch: Arch::Arm64,
    });
    assert_eq!(arm.java.unwrap().dir, rel("java-linux-arm-linux-arm64"));
}

#[test]
fn for_platform_override_without_top_level_java_is_none() {
    let mut launch = layered_launch();
    launch.java = None;
    assert_eq!(launch.for_platform(LINUX_X64).java, None);
    assert_eq!(launch.for_platform(WINDOWS_X64).java, None);
    assert_eq!(launch.for_platform(MAC_ARM).java, None);
}

fn java_manifest(files: Vec<FileEntry>) -> Manifest {
    let mut m = sample_manifest();
    m.launch.java = Some(JavaRef {
        dir: rel("runtimes/java17"),
        executable: rel("bin/java"),
    });
    m.launch.platforms.clear();
    m.files = files;
    m
}

fn file_entry(root: FileRoot, path: &str, platform: Option<Platform>) -> FileEntry {
    FileEntry {
        root,
        path: rel(path),
        hash: hash_bytes(path.as_bytes()),
        size: 1,
        category: Category::Strict,
        platforms: platform
            .map(|p| {
                vec![PlatformFilter {
                    os: p.os,
                    arch: Some(p.arch),
                }]
            })
            .unwrap_or_default(),
        group: None,
        executable: false,
    }
}

#[test]
fn java_for_needs_a_java_file_under_the_runtime_dir() {
    let m = java_manifest(vec![
        file_entry(
            FileRoot::Java,
            "runtimes/java17-linux-x86_64/lib/modules",
            Some(LINUX_X64),
        ),
        file_entry(
            FileRoot::Java,
            "runtimes/java17-windows-x86_64/lib/modules",
            Some(WINDOWS_X64),
        ),
    ]);
    assert_eq!(
        m.java_for(LINUX_X64),
        Some(JavaRef {
            dir: rel("runtimes/java17-linux-x86_64"),
            executable: rel("bin/java"),
        })
    );
    assert!(m.java_for(WINDOWS_X64).is_some());
    // No directory for this platform.
    assert_eq!(m.java_for(MAC_ARM), None);
}

#[test]
fn java_for_is_none_without_top_level_java() {
    let mut m = java_manifest(vec![file_entry(
        FileRoot::Java,
        "runtimes/java17-linux-x86_64/lib/modules",
        Some(LINUX_X64),
    )]);
    m.launch.java = None;
    assert_eq!(m.java_for(LINUX_X64), None);
}

#[test]
fn java_for_ignores_files_of_other_platforms_and_the_client() {
    // Only another platform's directory has files.
    let other = java_manifest(vec![file_entry(
        FileRoot::Java,
        "runtimes/java17-windows-x86_64/lib/modules",
        Some(WINDOWS_X64),
    )]);
    assert_eq!(other.java_for(LINUX_X64), None);
    // A client file at the runtime path is not a Java file.
    let client = java_manifest(vec![file_entry(
        FileRoot::Client,
        "runtimes/java17-linux-x86_64/lib/modules",
        None,
    )]);
    assert_eq!(client.java_for(LINUX_X64), None);
    // Nor is a Java file next to the directory, not under it.
    let sibling = java_manifest(vec![file_entry(
        FileRoot::Java,
        "runtimes/java17-linux-x86_64-extra/lib/modules",
        None,
    )]);
    assert_eq!(sibling.java_for(LINUX_X64), None);
}

#[test]
fn file_entry_applies_to() {
    let manifest = sample_manifest();
    let any = &manifest.files[0];
    let win_x64 = &manifest.files[1];
    let linux_any = &manifest.files[2];
    for p in [LINUX_X64, WINDOWS_X64, MAC_ARM] {
        assert!(any.applies_to(p));
    }
    assert!(win_x64.applies_to(WINDOWS_X64));
    assert!(!win_x64.applies_to(LINUX_X64));
    assert!(!win_x64.applies_to(Platform {
        os: Os::Windows,
        arch: Arch::Arm64
    }));
    assert!(linux_any.applies_to(LINUX_X64));
    assert!(!linux_any.applies_to(MAC_ARM));
}

// ----------------------------------------------------------------- profile

#[test]
fn profile_fixture_parses() {
    let p = ProfileFile::from_toml(FIXTURE).unwrap();
    assert_eq!(p.main_class, "cpw.mods.bootstraplauncher.BootstrapLauncher");
    assert_eq!(p.classpath.len(), 2);
    assert_eq!(p.module_path.len(), 1);
    assert_eq!(p.natives_dir, Some(rel("natives")));
    assert_eq!(p.working_dir, Some(rel("run")));
    assert_eq!(p.minecraft_version.as_deref(), Some("1.20.1"));
    assert_eq!(p.strict, [rel("mods"), rel("libraries")]);
    assert_eq!(p.linked, Linked::Dirs(vec![rel("config"), rel("saves")]));
    let java = p.java.as_ref().unwrap();
    assert_eq!(java.dir, rel("runtimes/java17"));
    assert_eq!(java.executable, rel("bin/java"));

    assert_eq!(p.mod_groups.len(), 2);
    assert!(p.mod_groups[0].enabled);
    assert!(!p.mod_groups[1].enabled, "enabled defaults to false");
    assert_eq!(p.mod_groups[1].description, None);
    assert_eq!(
        p.mod_groups[1].files,
        [rel("mods/shaders.jar"), rel("shaderpacks")]
    );

    assert_eq!(p.platforms.len(), 2);
    assert_eq!(p.platforms[0].os, Os::Windows);
    assert_eq!(p.platforms[0].arch, None);
    assert_eq!(
        p.platforms[0].java.as_ref().unwrap().dir,
        rel("runtimes/zulu17")
    );
    assert_eq!(p.platforms[1].arch, Some(Arch::Arm64));
    assert!(p.platforms[1].files.is_empty());
}

#[test]
fn profile_golden_and_round_trip() {
    let p = ProfileFile::from_toml(FIXTURE).unwrap();
    insta::assert_json_snapshot!("profile", p);
    let written = toml::to_string(&p).unwrap();
    assert_eq!(ProfileFile::from_toml(&written).unwrap(), p);
}

#[test]
fn profile_launch_is_the_manifest_launch() {
    let p = ProfileFile::from_toml(FIXTURE).unwrap();
    let launch = p.launch();
    insta::assert_json_snapshot!("profile_launch", launch);

    let win = launch.for_platform(WINDOWS_X64);
    assert_eq!(win.java.unwrap().dir, rel("runtimes/zulu17-windows-x86_64"));
    assert_eq!(win.natives_dir, Some(rel("natives/windows")));
    assert_eq!(
        win.classpath.last(),
        Some(&rel("libraries/lwjgl-windows.jar"))
    );
    let mac = launch.for_platform(MAC_ARM);
    assert_eq!(
        mac.jvm_args.last().map(String::as_str),
        Some("-XstartOnFirstThread")
    );
    assert_eq!(
        mac.game_args.last().map(String::as_str),
        Some("--fullscreen")
    );
    let linux = launch.for_platform(LINUX_X64);
    assert_eq!(linux.java.unwrap().dir, rel("runtimes/java17-linux-x86_64"));
}

#[test]
fn profile_defaults() {
    let p = ProfileFile::from_toml("main_class = \"M\"\n").unwrap();
    assert!(p.classpath.is_empty() && p.module_path.is_empty());
    assert!(p.jvm_args.is_empty() && p.game_args.is_empty());
    assert!(p.strict.is_empty());
    assert!(p.mod_groups.is_empty() && p.platforms.is_empty());
    assert_eq!((p.java, p.natives_dir, p.working_dir), (None, None, None));
    assert_eq!((p.auth_jvm_arg, p.minecraft_version), (None, None));
    assert_eq!(p.linked, Linked::Dirs(vec![rel("config")]));
    assert!(!p.test);
}

#[test]
fn profile_test_flag() {
    let p = ProfileFile::from_toml("main_class = \"M\"\ntest = true\n").unwrap();
    assert!(p.test);
    let written = toml::to_string(&p).unwrap();
    assert_eq!(ProfileFile::from_toml(&written).unwrap(), p);
    assert!(
        !ProfileFile::from_toml("main_class = \"M\"\ntest = false\n")
            .unwrap()
            .test
    );
    // The flag never reaches the manifest, and a typo still fails.
    assert!(ProfileFile::from_toml("main_class = \"M\"\ntset = true\n").is_err());
    assert!(ProfileFile::from_toml("main_class = \"M\"\ntest = \"yes\"\n").is_err());
}

#[test]
fn profile_linked_variants() {
    let linked = |v: &str| {
        ProfileFile::from_toml(&format!("main_class = \"M\"\nlinked = {v}\n"))
            .unwrap()
            .linked
    };
    assert_eq!(linked("[]"), Linked::Dirs(vec![]));
    assert_eq!(linked("[\"*\"]"), Linked::All);
    assert_eq!(
        linked("[\"a\", \"b/c\"]"),
        Linked::Dirs(vec![rel("a"), rel("b/c")])
    );
}

#[test]
fn profile_main_class_is_required() {
    assert!(ProfileFile::from_toml("classpath = []\n").is_err());
}

#[test]
fn profile_unknown_keys_fail() {
    let cases = [
        "main_class = \"M\"\nmain_clas = \"typo\"\n",
        "main_class = \"M\"\nasset_index=\"5\"\n",
        "main_class = \"M\"\n[[mod_groups]]\nid = \"a\"\nname = \"A\"\nfile = []\n",
        "main_class = \"M\"\n[[platforms]]\nos = \"linux\"\nnative_dir = \"x\"\n",
        "main_class = \"M\"\n[java]\ndir = \"j\"\nexecutable = \"bin/java\"\nextra = 1\n",
        "main_class = \"M\"\n[[platforms]]\nos = \"linux\"\n[platforms.java]\ndir = \"j\"\nextra = 1\n",
        "main_class = \"M\"\n[[platforms]]\nos = \"linux\"\n[platforms.java]\ndir = \"j\"\nexecutable = \"bin/java\"\n",
    ];
    for case in cases {
        assert!(
            matches!(ProfileFile::from_toml(case), Err(FormatError::Toml(_))),
            "{case}"
        );
    }
}

#[test]
fn profile_rejects_bad_values() {
    for case in [
        "main_class = \"M\"\nclasspath = [\"/abs.jar\"]\n",
        "main_class = \"M\"\nlinked = [\"*\", \"config\"]\n",
        "main_class = \"M\"\n[[platforms]]\nos = \"openbsd\"\n",
        "main_class = \"M\"\n[java]\ndir = \"../j\"\nexecutable = \"java\"\n",
    ] {
        assert!(ProfileFile::from_toml(case).is_err(), "{case}");
    }
}

// ------------------------------------------------------------------ assets

#[test]
fn asset_list_round_trip_and_golden() {
    let list = sample_assets();
    let bytes = list.to_json();
    assert_eq!(AssetList::from_json(&bytes).unwrap(), list);
    insta::assert_snapshot!("asset_list", json_text(bytes));
}

#[test]
fn asset_list_rejects_format_2() {
    let bytes = with_format_2(&sample_assets().to_json());
    assert!(matches!(
        AssetList::from_json(&bytes),
        Err(FormatError::UnsupportedFormat(2))
    ));
}

#[test]
fn mojang_index_with_flags() {
    let json = br#"{"objects":{"icons/icon_16x16.png":{"hash":"bdf48ef6b5d0d23bbb02e17d04865216179f510a","size":3665},
        "minecraft/sounds/a.ogg":{"hash":"5ff04807c356f1beed0b86ccf659b44b9983e3fa","size":10}},
        "virtual":true,"map_to_resources":true}"#;
    let index = MojangIndex::from_json(json).unwrap();
    assert!(index.is_virtual && index.map_to_resources);
    assert_eq!(index.objects.len(), 2);
    let icon = &index.objects["icons/icon_16x16.png"];
    assert_eq!(icon.hash, "bdf48ef6b5d0d23bbb02e17d04865216179f510a");
    assert_eq!(icon.size, 3665);
}

#[test]
fn mojang_index_without_flags() {
    let json = br#"{"objects":{"a":{"hash":"00","size":1}}}"#;
    let index = MojangIndex::from_json(json).unwrap();
    assert!(!index.is_virtual && !index.map_to_resources);
    assert_eq!(index.objects.len(), 1);

    let only_virtual = MojangIndex::from_json(br#"{"objects":{},"virtual":true}"#).unwrap();
    assert!(only_virtual.is_virtual && !only_virtual.map_to_resources);
    assert!(MojangIndex::from_json(b"{}").is_err());
}

// ----------------------------------------------------------------- release

#[test]
fn release_round_trip_and_golden() {
    let release = sample_release();
    let bytes = release.to_json();
    assert_eq!(ReleaseManifest::from_json(&bytes).unwrap(), release);
    insta::assert_snapshot!("release", json_text(bytes));
}

#[test]
fn release_rejects_format_2() {
    let bytes = with_format_2(&sample_release().to_json());
    assert!(matches!(
        ReleaseManifest::from_json(&bytes),
        Err(FormatError::UnsupportedFormat(2))
    ));
}

#[test]
fn release_rejects_unknown_artifact_kind() {
    let json = r#"{"format":1,"build":7,"sequence":1,"artifacts":[
        {"kind":"updater","os":"linux","arch":"x86_64","file_name":"f",
         "hash":"af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262","size":0}]}"#;
    assert!(ReleaseManifest::from_json(json.as_bytes()).is_err());
}

#[test]
fn release_rejects_a_string_build() {
    let json = r#"{"format":1,"build":"42","sequence":1}"#;
    assert!(ReleaseManifest::from_json(json.as_bytes()).is_err());
}

#[test]
fn artifact_kind_names_round_trip() {
    for kind in [
        ArtifactKind::Launcher,
        ArtifactKind::LauncherAppimage,
        ArtifactKind::Prestarter,
        ArtifactKind::PrestarterAppimage,
    ] {
        assert_eq!(kind.as_str().parse::<ArtifactKind>().unwrap(), kind);
        assert_eq!(kind.to_string(), kind.as_str());
        assert_eq!(serde_json::to_string(&kind).unwrap(), format!("\"{kind}\""));
    }
    assert!("Launcher".parse::<ArtifactKind>().is_err());
    assert!("".parse::<ArtifactKind>().is_err());
}

#[test]
fn release_artifact_lookup() {
    let release = sample_release();
    let found = release
        .artifact(ArtifactKind::LauncherAppimage, LINUX_X64)
        .unwrap();
    assert_eq!(found.file_name, "launcher.AppImage");
    // Right kind, wrong platform; right platform, wrong kind.
    assert!(release.artifact(ArtifactKind::Launcher, MAC_ARM).is_none());
    assert!(
        release
            .artifact(ArtifactKind::Prestarter, LINUX_X64)
            .is_none()
    );
    // The architecture counts too.
    let win_x64 = Platform::new(Os::Windows, Arch::X86_64);
    let win_arm = Platform::new(Os::Windows, Arch::Arm64);
    assert!(
        release
            .artifact(ArtifactKind::Prestarter, win_x64)
            .is_none()
    );
    assert_eq!(
        release
            .artifact(ArtifactKind::Prestarter, win_arm)
            .unwrap()
            .file_name,
        "prestarter.exe"
    );
}

#[test]
fn release_open_verifies_then_parses() {
    let sk = key();
    let release = sample_release();
    let bytes = release.to_json();
    let signed = SignedRef::create(&bytes, &sk);
    let opened = ReleaseManifest::open(&signed, &bytes, &[sk.public_key()]).unwrap();
    assert_eq!(opened, release);
}

#[test]
fn release_open_rejects_tampered_bytes_and_untrusted_keys() {
    let sk = key();
    let bytes = sample_release().to_json();
    let signed = SignedRef::create(&bytes, &sk);

    let mut tampered = bytes.clone();
    tampered[10] ^= 1;
    assert!(matches!(
        ReleaseManifest::open(&signed, &tampered, &[sk.public_key()]),
        Err(ReleaseError::Verify(VerifyError::HashMismatch))
    ));
    let mut longer = bytes.clone();
    longer.push(b' ');
    assert!(matches!(
        ReleaseManifest::open(&signed, &longer, &[sk.public_key()]),
        Err(ReleaseError::Verify(VerifyError::SizeMismatch { .. }))
    ));

    let other = SecretKey::generate().unwrap().public_key();
    assert!(matches!(
        ReleaseManifest::open(&signed, &bytes, &[other]),
        Err(ReleaseError::Verify(VerifyError::Signature(
            SignError::UntrustedKey
        )))
    ));
    assert!(matches!(
        ReleaseManifest::open(&signed, &bytes, &[]),
        Err(ReleaseError::Verify(_))
    ));
}

#[test]
fn release_open_signed_garbage_is_a_format_error() {
    let sk = key();
    let bytes = b"not json".to_vec();
    let signed = SignedRef::create(&bytes, &sk);
    assert!(matches!(
        ReleaseManifest::open(&signed, &bytes, &[sk.public_key()]),
        Err(ReleaseError::Format(_))
    ));
}

// ----------------------------------------------------------------- install

fn sample_record() -> InstallRecord {
    InstallRecord {
        format: FORMAT_VERSION,
        launcher_kind: ArtifactKind::LauncherAppimage,
        launcher_file: Some("launcher.AppImage".into()),
        prestarter: Some(PrestarterLocation {
            path: "/home/p/Downloads/prestarter.AppImage".into(),
            kind: ArtifactKind::PrestarterAppimage,
        }),
    }
}

#[test]
fn install_record_round_trip_and_golden() {
    let record = sample_record();
    let bytes = record.to_json();
    assert_eq!(InstallRecord::from_json(&bytes).unwrap(), record);
    insta::assert_snapshot!("install_record", json_text(bytes));
}

#[test]
fn install_record_new_is_a_plain_launcher_with_nothing_else() {
    let record = InstallRecord::new();
    assert_eq!(record.format, FORMAT_VERSION);
    assert_eq!(record.launcher_kind, ArtifactKind::Launcher);
    assert_eq!(record.launcher_file, None);
    assert_eq!(record.prestarter, None);
    let bytes = record.to_json();
    assert_eq!(
        json_text(bytes.clone()),
        r#"{"format":1,"launcher_kind":"launcher"}"#
    );
    assert_eq!(InstallRecord::from_json(&bytes).unwrap(), record);
}

#[test]
fn install_record_rejects_format_2() {
    let bytes = with_format_2(&sample_record().to_json());
    assert!(matches!(
        InstallRecord::from_json(&bytes),
        Err(FormatError::UnsupportedFormat(2))
    ));
}

#[test]
fn install_record_rejects_unknown_kinds() {
    let json = r#"{"format":1,"launcher_kind":"installer"}"#;
    assert!(InstallRecord::from_json(json.as_bytes()).is_err());
    let json = r#"{"format":1,"launcher_kind":"launcher","prestarter":{"path":"/p","kind":"x"}}"#;
    assert!(InstallRecord::from_json(json.as_bytes()).is_err());
}

// -------------------------------------------------------------- signed ref

#[test]
fn signed_ref_round_trip_and_golden() {
    let target = sample_manifest().to_json();
    let r = SignedRef::create(&target, &key());
    assert_eq!(r.format, FORMAT_VERSION);
    let bytes = r.to_json();
    assert_eq!(SignedRef::from_json(&bytes).unwrap(), r);
    insta::assert_snapshot!("signed_ref", json_text(bytes));
}

#[test]
fn signed_ref_rejects_format_2() {
    let r = SignedRef::create(b"x", &key());
    let bytes = with_format_2(&r.to_json());
    assert!(matches!(
        SignedRef::from_json(&bytes),
        Err(FormatError::UnsupportedFormat(2))
    ));
}

#[test]
fn signed_ref_valid_opens() {
    let sk = key();
    let target = sample_manifest().to_json();
    let r = SignedRef::create(&target, &sk);
    assert_eq!(r.size, target.len() as u64);
    assert_eq!(r.hash, hash_bytes(&target));
    r.open(&target, &[sk.public_key()]).unwrap();

    // Any one of several trusted keys is enough.
    let other = SecretKey::generate().unwrap().public_key();
    r.open(&target, &[other, sk.public_key()]).unwrap();

    // Survives a trip through JSON.
    let reread = SignedRef::from_json(&r.to_json()).unwrap();
    reread.open(&target, &[sk.public_key()]).unwrap();
}

#[test]
fn signed_ref_flipped_target_byte_is_hash_mismatch() {
    let sk = key();
    let mut target = sample_manifest().to_json();
    let r = SignedRef::create(&target, &sk);
    target[10] ^= 1;
    assert!(matches!(
        r.open(&target, &[sk.public_key()]),
        Err(VerifyError::HashMismatch)
    ));
}

#[test]
fn signed_ref_changed_size_is_size_mismatch() {
    let sk = key();
    let target = sample_manifest().to_json();
    let mut r = SignedRef::create(&target, &sk);
    r.size += 1;
    assert!(matches!(
        r.open(&target, &[sk.public_key()]),
        Err(VerifyError::SizeMismatch { expected, actual })
            if expected == target.len() as u64 + 1 && actual == target.len() as u64
    ));
    // A truncated target is a size mismatch too.
    let r = SignedRef::create(&target, &sk);
    assert!(matches!(
        r.open(&target[..target.len() - 1], &[sk.public_key()]),
        Err(VerifyError::SizeMismatch { .. })
    ));
}

#[test]
fn signed_ref_altered_signature_is_bad_signature() {
    let sk = key();
    let target = b"target bytes";
    let mut r = SignedRef::create(target, &sk);
    r.signature.signature[0] ^= 1;
    assert!(matches!(
        r.open(target, &[sk.public_key()]),
        Err(VerifyError::Signature(SignError::BadSignature))
    ));
}

#[test]
fn signed_ref_swapped_hash_does_not_validate_other_content() {
    // An attacker who rewrites hash and size to match other content still
    // cannot reuse the signature.
    let sk = key();
    let mut r = SignedRef::create(b"original", &sk);
    let evil = b"evil data";
    r.hash = hash_bytes(evil);
    r.size = evil.len() as u64;
    assert!(matches!(
        r.open(evil, &[sk.public_key()]),
        Err(VerifyError::Signature(SignError::BadSignature))
    ));
}

#[test]
fn signed_ref_untrusted_key() {
    let sk = key();
    let target = b"target";
    let r = SignedRef::create(target, &sk);
    let other: PublicKey = SecretKey::generate().unwrap().public_key();
    assert!(matches!(
        r.open(target, &[other]),
        Err(VerifyError::Signature(SignError::UntrustedKey))
    ));
    assert!(matches!(
        r.open(target, &[]),
        Err(VerifyError::Signature(SignError::UntrustedKey))
    ));
}

#[test]
fn signed_ref_changed_public_key_is_not_trusted() {
    let sk = key();
    let target = b"target";
    let mut r = SignedRef::create(target, &sk);
    let attacker = SecretKey::generate().unwrap();
    r.signature.public_key = attacker.public_key();
    assert!(matches!(
        r.open(target, &[sk.public_key()]),
        Err(VerifyError::Signature(SignError::UntrustedKey))
    ));
}

#[test]
fn verify_object_checks_size_and_hash() {
    let data = b"object bytes";
    let good = object(data);
    verify_object(data, &good).unwrap();

    let mut flipped = data.to_vec();
    flipped[0] ^= 1;
    assert!(matches!(
        verify_object(&flipped, &good),
        Err(VerifyError::HashMismatch)
    ));
    assert!(matches!(
        verify_object(&data[1..], &good),
        Err(VerifyError::SizeMismatch { .. })
    ));
    let wrong_hash = ObjectRef {
        hash: Blake3Hash([0; 32]),
        size: good.size,
    };
    assert!(matches!(
        verify_object(data, &wrong_hash),
        Err(VerifyError::HashMismatch)
    ));
}

// ----------------------------------------------------------------- storage

#[test]
fn storage_keys() {
    let h = hash_bytes(b"");
    assert_eq!(
        object_key(&h),
        "objects/af/af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262"
    );
    assert_eq!(
        profile_ref_key(&id("survival")),
        "profiles/survival/current.json"
    );
    assert_eq!(
        test_profile_ref_key(&id("survival")),
        "test/profiles/survival/current.json"
    );
    assert_eq!(
        ref_key(&id("survival"), false),
        profile_ref_key(&id("survival"))
    );
    assert_eq!(
        ref_key(&id("survival"), true),
        test_profile_ref_key(&id("survival"))
    );
    assert_eq!(RELEASE_REF_KEY, "launcher/current.json");
}

// ---------------------------------------------------------------- contacts

#[test]
fn manifest_with_contacts_round_trips() {
    let mut m = sample_manifest();
    m.contacts = Contacts(vec![
        "Discord: [our server](https://discord.gg/x)".into(),
        "E-mail: admin@example.org".into(),
    ]);
    let json = json_text(m.to_json());
    assert!(
        json.contains(
            r#""contacts":["Discord: [our server](https://discord.gg/x)","E-mail: admin@example.org"]"#
        ),
        "{json}"
    );
    assert_eq!(Manifest::from_json(json.as_bytes()).unwrap(), m);
}

#[test]
fn manifest_without_contacts_has_no_key() {
    assert!(!json_text(sample_manifest().to_json()).contains("contacts"));
}

// -------------------------------------------------------- minecraft version

#[test]
fn minecraft_version_round_trips_through_toml_and_manifest() {
    let p = ProfileFile::from_toml("main_class = \"M\"\nminecraft_version = \"1.7.10\"\n").unwrap();
    assert_eq!(p.minecraft_version.as_deref(), Some("1.7.10"));
    let written = toml::to_string(&p).unwrap();
    assert!(
        written.contains("minecraft_version = \"1.7.10\""),
        "{written}"
    );
    assert_eq!(ProfileFile::from_toml(&written).unwrap(), p);

    let mut m = Manifest::new(id("p"), 1, p.launch());
    m.minecraft_version = p.minecraft_version.clone();
    let json = json_text(m.to_json());
    assert!(json.contains(r#""minecraft_version":"1.7.10""#), "{json}");
    let back = Manifest::from_json(json.as_bytes()).unwrap();
    assert_eq!(back.minecraft_version.as_deref(), Some("1.7.10"));
    assert_eq!(back, m);
}

#[test]
fn manifest_without_a_minecraft_version_has_no_key() {
    let m = Manifest::new(
        id("p"),
        1,
        ProfileFile::from_toml("main_class = \"M\"\n")
            .unwrap()
            .launch(),
    );
    assert!(!json_text(m.to_json()).contains("minecraft_version"));
}
