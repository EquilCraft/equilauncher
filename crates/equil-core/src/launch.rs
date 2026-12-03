//! Building the Java command line from the profile alone.
//!
//! The function here is pure: it reads the manifest's launch section and the
//! values the caller supplies, and returns what to spawn. It knows nothing
//! about Minecraft versions; every game-specific flag comes from the profile.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use equil_api::Secret;
use equil_format::manifest::Launch;
use equil_format::paths::RelPath;
use equil_format::placeholder::substitute;
use equil_format::platform::{Os, Platform};
use uuid::Uuid;

use crate::assets::AssetsInfo;

/// Environment variables that would inject options into the player's JVM.
const ENV_REMOVE: [&str; 3] = ["JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"];

/// Placeholder names the launcher fills itself. The backend cannot override
/// them, even when the launcher has no value for one of them.
const BUILTINS: [&str; 11] = [
    "username",
    "uuid",
    "access_token",
    "max_memory",
    "game_dir",
    "natives_dir",
    "classpath",
    "module_path",
    "assets_dir",
    "game_assets",
    "asset_index",
];

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("the profile has no Java for {platform:?}")]
    NoJava { platform: Platform },
}

/// Everything the command line needs besides the profile's launch section.
#[derive(Debug, Clone)]
pub struct LaunchContext {
    pub platform: Platform,
    /// The client directory of the profile.
    pub game_dir: PathBuf,
    /// The shared `<data>/java`; the profile's `java.dir` is relative to it.
    pub java_root: PathBuf,
    /// Present when the manifest has assets.
    pub assets: Option<AssetsInfo>,
    pub username: String,
    pub uuid: Uuid,
    pub game_token: Secret,
    pub max_memory_mib: u32,
    /// The `values` of the backend's session reply.
    pub session_values: BTreeMap<String, String>,
}

/// What to spawn. `Debug` hides the game token.
#[derive(Clone)]
pub struct CommandSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// Variables to remove from the child's environment.
    pub env_remove: Vec<&'static str>,
    /// Variables to set in the child's environment, applied after
    /// `env_remove`. Empty from [`build_command`]; plugins add to it.
    pub env: Vec<(String, String)>,
    /// Kept only to redact `Debug`.
    token: Secret,
}

impl fmt::Debug for CommandSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let token = self.token.expose();
        let args: Vec<String> = self
            .args
            .iter()
            .map(|arg| {
                if token.is_empty() {
                    arg.clone()
                } else {
                    arg.replace(token, "***")
                }
            })
            .collect();
        f.debug_struct("CommandSpec")
            .field("program", &self.program)
            .field("args", &args)
            .field("cwd", &self.cwd)
            .field("env_remove", &self.env_remove)
            // Names only: a value may be a secret.
            .field(
                "env",
                &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .finish()
    }
}

/// Resolves the launch section for the context's platform and substitutes the
/// placeholders. Nothing is added to what the profile lists, not even a
/// classpath flag.
pub fn build_command(launch: &Launch, ctx: &LaunchContext) -> Result<CommandSpec, LaunchError> {
    let resolved = launch.for_platform(ctx.platform);
    let java = resolved.java.as_ref().ok_or(LaunchError::NoJava {
        platform: ctx.platform,
    })?;
    let program = java.executable.to_path(&java.dir.to_path(&ctx.java_root));

    let values = builtin_values(&resolved, ctx);
    let lookup = |name: &str| -> Option<String> {
        if let Some(value) = values.get(name) {
            return Some(value.clone());
        }
        if BUILTINS.contains(&name) {
            return None;
        }
        ctx.session_values.get(name).cloned()
    };

    let args = resolved
        .jvm_args
        .iter()
        .chain(resolved.auth_jvm_arg.iter())
        .chain(std::iter::once(&resolved.main_class))
        .chain(resolved.game_args.iter())
        .map(|arg| substitute(arg, lookup))
        .collect();

    let cwd = match &resolved.working_dir {
        Some(dir) => dir.to_path(&ctx.game_dir),
        None => ctx.game_dir.clone(),
    };
    Ok(CommandSpec {
        program,
        args,
        cwd,
        env_remove: ENV_REMOVE.to_vec(),
        env: Vec::new(),
        token: ctx.game_token.clone(),
    })
}

fn builtin_values(
    resolved: &equil_format::manifest::ResolvedLaunch,
    ctx: &LaunchContext,
) -> BTreeMap<&'static str, String> {
    let sep = if ctx.platform.os == Os::Windows {
        ";"
    } else {
        ":"
    };
    let mut values = BTreeMap::new();
    values.insert("username", ctx.username.clone());
    values.insert("uuid", ctx.uuid.simple().to_string());
    values.insert("access_token", ctx.game_token.expose().to_owned());
    values.insert("max_memory", ctx.max_memory_mib.to_string());
    values.insert("game_dir", path_str(&ctx.game_dir));
    if let Some(dir) = &resolved.natives_dir {
        values.insert("natives_dir", path_str(&dir.to_path(&ctx.game_dir)));
    }
    values.insert(
        "classpath",
        join_paths(&resolved.classpath, &ctx.game_dir, sep),
    );
    values.insert(
        "module_path",
        join_paths(&resolved.module_path, &ctx.game_dir, sep),
    );
    if let Some(assets) = &ctx.assets {
        values.insert("assets_dir", path_str(&assets.assets_dir));
        values.insert("game_assets", path_str(&assets.game_assets));
        values.insert("asset_index", assets.index_id.clone());
    }
    values
}

fn join_paths(entries: &[RelPath], base: &Path, sep: &str) -> String {
    entries
        .iter()
        .map(|entry| path_str(&entry.to_path(base)))
        .collect::<Vec<_>>()
        .join(sep)
}

fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use equil_format::manifest::{JavaRef, PlatformJava, PlatformLaunch};
    use equil_format::platform::Arch;

    use super::*;

    const LINUX: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };
    const WINDOWS: Platform = Platform {
        os: Os::Windows,
        arch: Arch::X86_64,
    };
    const TOKEN: &str = "tok-secret-123";
    const UUID: &str = "0123456789abcdef0123456789abcdef";

    fn rel(s: &str) -> RelPath {
        RelPath::new(s).unwrap()
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    /// `base` joined with the `/`-separated `rel` as the host joins paths:
    /// on Windows the added parts are separated by `\`.
    fn under(base: &str, rel: &str) -> String {
        rel.split('/')
            .fold(PathBuf::from(base), |path, part| path.join(part))
            .to_string_lossy()
            .into_owned()
    }

    fn java() -> JavaRef {
        JavaRef {
            dir: rel("jre/17"),
            executable: rel("bin/java"),
        }
    }

    fn base_launch() -> Launch {
        Launch {
            main_class: "net.minecraft.client.main.Main".to_owned(),
            classpath: Vec::new(),
            module_path: Vec::new(),
            jvm_args: Vec::new(),
            game_args: Vec::new(),
            natives_dir: None,
            working_dir: None,
            auth_jvm_arg: None,
            java: Some(java()),
            platforms: Vec::new(),
        }
    }

    fn ctx(platform: Platform) -> LaunchContext {
        LaunchContext {
            platform,
            game_dir: PathBuf::from("/data/clients/p"),
            java_root: PathBuf::from("/data/java"),
            assets: None,
            username: "Steve".to_owned(),
            uuid: Uuid::parse_str("01234567-89ab-cdef-0123-456789abcdef").unwrap(),
            game_token: Secret::new(TOKEN),
            max_memory_mib: 2048,
            session_values: BTreeMap::new(),
        }
    }

    fn assets(game_assets: &str) -> AssetsInfo {
        AssetsInfo {
            index_id: "1.7.10".to_owned(),
            assets_dir: PathBuf::from("/data/assets"),
            game_assets: PathBuf::from(game_assets),
        }
    }

    #[test]
    fn old_style_launch_builds_exact_args() {
        let launch = Launch {
            jvm_args: strings(&[
                "-Xmx${max_memory}M",
                "-Djava.library.path=${natives_dir}",
                "-cp",
                "${classpath}",
            ]),
            classpath: vec![rel("libraries/a.jar"), rel("minecraft.jar")],
            natives_dir: Some(rel("natives")),
            game_args: strings(&[
                "--username",
                "${username}",
                "--uuid",
                "${uuid}",
                "--accessToken",
                "${access_token}",
                "--assetsDir",
                "${assets_dir}",
                "--assetIndex",
                "${asset_index}",
            ]),
            ..base_launch()
        };
        let mut ctx = ctx(LINUX);
        ctx.assets = Some(assets("/data/assets/virtual/1.7.10"));
        let spec = build_command(&launch, &ctx).unwrap();
        assert_eq!(
            spec.program,
            PathBuf::from("/data/java/jre/17-linux-x86_64/bin/java")
        );
        assert_eq!(spec.cwd, PathBuf::from("/data/clients/p"));
        let natives = format!(
            "-Djava.library.path={}",
            under("/data/clients/p", "natives")
        );
        let classpath = format!(
            "{}:{}",
            under("/data/clients/p", "libraries/a.jar"),
            under("/data/clients/p", "minecraft.jar")
        );
        assert_eq!(
            spec.args,
            strings(&[
                "-Xmx2048M",
                &natives,
                "-cp",
                &classpath,
                "net.minecraft.client.main.Main",
                "--username",
                "Steve",
                "--uuid",
                UUID,
                "--accessToken",
                TOKEN,
                "--assetsDir",
                "/data/assets",
                "--assetIndex",
                "1.7.10",
            ])
        );
        assert_eq!(
            spec.env_remove,
            vec!["JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS"]
        );
    }

    #[test]
    fn modern_launch_builds_exact_args() {
        let launch = Launch {
            jvm_args: strings(&[
                "-p",
                "${module_path}",
                "--add-modules",
                "ALL-MODULE-PATH",
                "-cp",
                "${classpath}",
            ]),
            classpath: vec![rel("libraries/a.jar")],
            module_path: vec![rel("libraries/m1.jar"), rel("libraries/m2.jar")],
            main_class: "cpw.mods.bootstraplauncher.BootstrapLauncher".to_owned(),
            game_args: strings(&["--gameDir", "${game_dir}", "--assetsDir", "${game_assets}"]),
            working_dir: Some(rel("run")),
            ..base_launch()
        };
        let mut ctx = ctx(LINUX);
        ctx.assets = Some(assets("/data/assets"));
        let spec = build_command(&launch, &ctx).unwrap();
        assert_eq!(spec.cwd, PathBuf::from("/data/clients/p/run"));
        let module_path = format!(
            "{}:{}",
            under("/data/clients/p", "libraries/m1.jar"),
            under("/data/clients/p", "libraries/m2.jar")
        );
        assert_eq!(
            spec.args,
            strings(&[
                "-p",
                &module_path,
                "--add-modules",
                "ALL-MODULE-PATH",
                "-cp",
                &under("/data/clients/p", "libraries/a.jar"),
                "cpw.mods.bootstraplauncher.BootstrapLauncher",
                "--gameDir",
                "/data/clients/p",
                "--assetsDir",
                "/data/assets",
            ])
        );
    }

    #[test]
    fn platform_section_overrides_java_and_appends_args() {
        let launch = Launch {
            jvm_args: strings(&["-Dcommon"]),
            game_args: strings(&["--common"]),
            platforms: vec![
                PlatformLaunch {
                    os: Os::Linux,
                    arch: None,
                    java: Some(PlatformJava {
                        dir: rel("jre/linux"),
                    }),
                    natives_dir: None,
                    classpath: Vec::new(),
                    module_path: Vec::new(),
                    jvm_args: strings(&["-Dlinux"]),
                    game_args: strings(&["--linux"]),
                },
                PlatformLaunch {
                    os: Os::Windows,
                    arch: None,
                    java: None,
                    natives_dir: None,
                    classpath: Vec::new(),
                    module_path: Vec::new(),
                    jvm_args: strings(&["-Dwindows"]),
                    game_args: Vec::new(),
                },
            ],
            ..base_launch()
        };
        let spec = build_command(&launch, &ctx(LINUX)).unwrap();
        assert_eq!(
            spec.program,
            PathBuf::from("/data/java/jre/linux-linux-x86_64/bin/java")
        );
        assert_eq!(
            spec.args,
            strings(&[
                "-Dcommon",
                "-Dlinux",
                "net.minecraft.client.main.Main",
                "--common",
                "--linux",
            ])
        );
    }

    #[test]
    fn auth_arg_sits_between_jvm_args_and_main_class() {
        let mut launch = Launch {
            jvm_args: strings(&["-Xss1M"]),
            auth_jvm_arg: Some("-Dauth=${access_token}".to_owned()),
            ..base_launch()
        };
        let spec = build_command(&launch, &ctx(LINUX)).unwrap();
        assert_eq!(
            spec.args,
            strings(&[
                "-Xss1M",
                &format!("-Dauth={TOKEN}"),
                "net.minecraft.client.main.Main"
            ])
        );
        launch.auth_jvm_arg = None;
        let spec = build_command(&launch, &ctx(LINUX)).unwrap();
        assert_eq!(
            spec.args,
            strings(&["-Xss1M", "net.minecraft.client.main.Main"])
        );
    }

    #[test]
    fn session_values_fill_other_names_but_builtins_win() {
        let launch = Launch {
            game_args: strings(&[
                "${server}",
                "${username}",
                "${natives_dir}",
                "${assets_dir}",
            ]),
            ..base_launch()
        };
        let mut ctx = ctx(LINUX);
        ctx.session_values = [
            ("server", "play.example.org"),
            ("username", "Hacker"),
            ("natives_dir", "/evil"),
            ("assets_dir", "/evil"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
        let spec = build_command(&launch, &ctx).unwrap();
        assert_eq!(
            spec.args[1..],
            strings(&[
                "play.example.org",
                "Steve",
                // Built-ins without a value stay verbatim, not backend-supplied.
                "${natives_dir}",
                "${assets_dir}",
            ])
        );
    }

    #[test]
    fn unknown_placeholder_is_kept() {
        let launch = Launch {
            game_args: strings(&["--x=${nope}"]),
            ..base_launch()
        };
        let spec = build_command(&launch, &ctx(LINUX)).unwrap();
        assert_eq!(spec.args[1], "--x=${nope}");
    }

    #[test]
    fn windows_uses_semicolons() {
        let launch = Launch {
            classpath: vec![rel("a.jar"), rel("b.jar")],
            game_args: strings(&["${classpath}"]),
            ..base_launch()
        };
        let linux = build_command(&launch, &ctx(LINUX)).unwrap();
        assert!(linux.args[1].contains(':') && !linux.args[1].contains(';'));
        let windows = build_command(&launch, &ctx(WINDOWS)).unwrap();
        assert!(windows.args[1].contains(';'));
        assert_eq!(windows.args[1].split(';').count(), 2);
    }

    #[test]
    fn missing_java_is_an_error() {
        let launch = Launch {
            java: None,
            ..base_launch()
        };
        let err = build_command(&launch, &ctx(LINUX)).unwrap_err();
        assert!(matches!(err, LaunchError::NoJava { platform } if platform == LINUX));
    }

    #[test]
    fn debug_hides_the_token() {
        let launch = Launch {
            jvm_args: strings(&["-Dtoken=${access_token}"]),
            game_args: strings(&["--accessToken", "${access_token}"]),
            ..base_launch()
        };
        let spec = build_command(&launch, &ctx(LINUX)).unwrap();
        assert!(spec.args.iter().any(|a| a.contains(TOKEN)));
        let shown = format!("{spec:?}");
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(shown.contains("-Dtoken=***"), "{shown}");
    }
}
