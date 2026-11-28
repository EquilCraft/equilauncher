//! The plugin API of a project build: a Rust crate compiled into the launcher
//! that hooks the moments below. Every hook has a no-op default, so a plugin
//! implements only what it needs.

use std::sync::Arc;

use equil_api::wire::ProfileInfo;
use equil_core::accounts::{AccountInfo, ActiveAccount};
use equil_core::games::{GameEnd, GameKey};
use equil_core::hooks::{LaunchHook, LaunchInfo};
use equil_core::launch::CommandSpec;
use gpui::{AnyElement, App, Context, Entity, Window};

use crate::app::{LauncherModel, Route};
use crate::screens::play::{ResultKind, result_kind};

/// A compiled-in extension of the launcher.
///
/// Plugins are added to the builder in order; every hook runs the plugins in
/// that order. All hooks except [`Plugin::pre_launch`] run on the UI thread
/// and must return quickly: spawn the work (`cx.spawn`, `cx.background_spawn`)
/// instead of blocking.
pub trait Plugin: Send + Sync + 'static {
    /// The app has started: fonts, theme and strings are set, the window is
    /// open, and the model has not started connecting yet. Runs once, on the
    /// UI thread, right before the model starts.
    fn start(&self, _model: &mut LauncherModel, _cx: &mut Context<LauncherModel>) {}

    /// A login flow finished and the account is saved. Runs on the UI thread
    /// before the launcher uses the account, so before its servers are asked.
    fn login(
        &self,
        _account: &ActiveAccount,
        _model: &mut LauncherModel,
        _cx: &mut Context<LauncherModel>,
    ) {
    }

    /// The backend listed the servers of `account`. Runs on the UI thread
    /// every time a list arrives (on an account switch and on a reload), before
    /// the list is stored and the selection is chosen from it. The plugin may
    /// remove, add or reorder entries.
    fn profiles(&self, _account: &AccountInfo, _profiles: &mut Vec<ProfileInfo>) {}

    /// The game's command is built and has not been spawned yet. Runs on a
    /// tokio worker thread of the launch, so it may block briefly but must not
    /// touch the UI. The plugin may change the arguments and the environment.
    fn pre_launch(&self, _info: &LaunchInfo<'_>, _command: &mut CommandSpec) {}

    /// A game ended, however it did (see [`is_crash`]), or its Play failed or
    /// was cancelled. Runs on the UI thread, once per ended game, before the
    /// launcher shows its own result.
    fn game_ended(
        &self,
        _key: &GameKey,
        _end: &GameEnd,
        _model: &mut LauncherModel,
        _cx: &mut Context<LauncherModel>,
    ) {
    }

    /// Draws the screen of `route` instead of the built-in one. Runs on the UI
    /// thread at every render of the window; the first plugin that returns
    /// `Some` wins. A [`Route::Plugin`] that no plugin draws shows the main
    /// screen, and Ctrl+A selects in it. On a screen a plugin draws, Ctrl+A is
    /// left to the app-wide handler, which selects where the pointer last was,
    /// unless a dialog or an overlay is on top.
    fn screen(
        &self,
        _route: &Route,
        _model: &Entity<LauncherModel>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        None
    }
}

/// Whether the game closed with an error: neither a clean exit, a stop by the
/// player, a launcher kill (tampering), a cancel nor a failed Play.
pub fn is_crash(end: &GameEnd) -> bool {
    result_kind(end) == ResultKind::ExitError
}

/// Runs the `profiles` hook of `plugins` in order.
pub(crate) fn run_profile_hooks(
    plugins: &[Arc<dyn Plugin>],
    account: &AccountInfo,
    profiles: &mut Vec<ProfileInfo>,
) {
    for plugin in plugins {
        plugin.profiles(account, profiles);
    }
}

/// Gives a plugin's `pre_launch` to the core, which knows no plugins.
pub(crate) struct PluginLaunchHook(pub(crate) Arc<dyn Plugin>);

impl LaunchHook for PluginLaunchHook {
    fn pre_launch(&self, info: &LaunchInfo<'_>, command: &mut CommandSpec) {
        self.0.pre_launch(info, command);
    }
}

/// The launch hooks of `plugins`, in order.
pub(crate) fn launch_hooks(plugins: &[Arc<dyn Plugin>]) -> Vec<Arc<dyn LaunchHook>> {
    plugins
        .iter()
        .map(|plugin| Arc::new(PluginLaunchHook(Arc::clone(plugin))) as Arc<dyn LaunchHook>)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use equil_core::game::GameExit;
    use equil_core::instance::InstanceError;
    use uuid::Uuid;

    use super::*;

    fn exit(code: Option<i32>, stopped: bool, tampered: bool) -> GameEnd {
        GameEnd::Exited(GameExit {
            code,
            tampered: tampered.then(|| PathBuf::from("mods/a.jar")),
            stopped,
            session_ok: true,
        })
    }

    #[test]
    fn only_a_game_that_closed_with_an_error_is_a_crash() {
        assert!(!is_crash(&exit(Some(0), false, false)), "exit 0");
        assert!(is_crash(&exit(Some(1), false, false)), "exit 1");
        assert!(is_crash(&exit(None, false, false)), "a signal");
        assert!(!is_crash(&exit(Some(1), true, false)), "stopped");
        assert!(!is_crash(&exit(None, true, false)), "stopped by a signal");
        assert!(!is_crash(&exit(None, false, true)), "tampered");
        assert!(!is_crash(&GameEnd::Cancelled), "cancelled");
        let failed = GameEnd::Failed(Arc::new(InstanceError::AlreadyPlaying));
        assert!(!is_crash(&failed), "failed");
    }

    fn profile(id: &str) -> ProfileInfo {
        ProfileInfo {
            id: id.to_owned(),
            name: id.to_owned(),
            description: None,
            version: None,
            test: false,
            maintenance: false,
            maintenance_message: None,
            // Tests never open it.
            manifest_url: "https://example.org/".parse().unwrap(),
        }
    }

    /// Appends `tag` to the id of every profile and records the account.
    struct Tagger {
        tag: &'static str,
        seen: Mutex<Vec<String>>,
    }

    impl Plugin for Tagger {
        fn profiles(&self, account: &AccountInfo, profiles: &mut Vec<ProfileInfo>) {
            self.seen.lock().unwrap().push(account.username.clone());
            for profile in profiles.iter_mut() {
                profile.id.push_str(self.tag);
            }
            profiles.push(profile(self.tag));
        }
    }

    #[test]
    fn the_profile_hooks_of_two_plugins_apply_in_order() {
        let first = Arc::new(Tagger {
            tag: "-a",
            seen: Mutex::new(Vec::new()),
        });
        let second = Arc::new(Tagger {
            tag: "-b",
            seen: Mutex::new(Vec::new()),
        });
        let plugins: Vec<Arc<dyn Plugin>> = vec![first.clone(), second.clone()];
        let account = AccountInfo {
            uuid: Uuid::nil(),
            username: "Steve".to_owned(),
            skin_url: None,
        };
        let mut profiles = vec![profile("main")];
        run_profile_hooks(&plugins, &account, &mut profiles);
        let ids: Vec<_> = profiles.iter().map(|p| p.id.as_str()).collect();
        // The second plugin sees what the first one left.
        assert_eq!(ids, ["main-a-b", "-a-b", "-b"]);
        assert_eq!(*first.seen.lock().unwrap(), ["Steve"]);
        assert_eq!(*second.seen.lock().unwrap(), ["Steve"]);
    }

    /// Adds an argument and an environment variable named after itself.
    struct Launcher(&'static str);

    impl Plugin for Launcher {
        fn pre_launch(&self, info: &LaunchInfo<'_>, command: &mut CommandSpec) {
            command.args.push(format!("{}:{}", self.0, info.profile_id));
            command.env.push((self.0.to_owned(), "1".to_owned()));
        }
    }

    fn command() -> CommandSpec {
        use equil_api::Secret;
        use equil_core::launch::{LaunchContext, build_command};
        use equil_format::manifest::{JavaRef, Launch};
        use equil_format::paths::RelPath;
        use equil_format::platform::{Arch, Os, Platform};

        let launch = Launch {
            main_class: "Main".to_owned(),
            classpath: Vec::new(),
            module_path: Vec::new(),
            jvm_args: Vec::new(),
            game_args: Vec::new(),
            natives_dir: None,
            working_dir: None,
            auth_jvm_arg: None,
            java: Some(JavaRef {
                dir: RelPath::new("jre").unwrap(),
                executable: RelPath::new("bin/java").unwrap(),
            }),
            platforms: Vec::new(),
        };
        let ctx = LaunchContext {
            platform: Platform {
                os: Os::Linux,
                arch: Arch::X86_64,
            },
            game_dir: PathBuf::from("/data/clients/p"),
            java_root: PathBuf::from("/data/java"),
            assets: None,
            username: "Steve".to_owned(),
            uuid: Uuid::nil(),
            game_token: Secret::new("tok"),
            max_memory_mib: 1024,
            session_values: Default::default(),
        };
        build_command(&launch, &ctx).unwrap()
    }

    #[test]
    fn the_launch_hooks_of_two_plugins_apply_in_order_to_one_command() {
        use equil_format::manifest::Manifest;
        use equil_format::paths::ProfileId;

        let plugins: Vec<Arc<dyn Plugin>> = vec![Arc::new(Launcher("a")), Arc::new(Launcher("b"))];
        let hooks = launch_hooks(&plugins);
        assert_eq!(hooks.len(), 2);

        let mut spec = command();
        let before = spec.args.clone();
        let manifest = Manifest::new(
            ProfileId::new("main").unwrap(),
            1,
            equil_format::manifest::Launch {
                main_class: "Main".to_owned(),
                classpath: Vec::new(),
                module_path: Vec::new(),
                jvm_args: Vec::new(),
                game_args: Vec::new(),
                natives_dir: None,
                working_dir: None,
                auth_jvm_arg: None,
                java: None,
                platforms: Vec::new(),
            },
        );
        let account = AccountInfo {
            uuid: Uuid::nil(),
            username: "Steve".to_owned(),
            skin_url: None,
        };
        let info = LaunchInfo {
            profile_id: "main",
            account: &account,
            manifest: &manifest,
            game_dir: std::path::Path::new("/data/clients/main"),
        };
        for hook in &hooks {
            hook.pre_launch(&info, &mut spec);
        }
        let mut expected = before;
        expected.extend(["a:main".to_owned(), "b:main".to_owned()]);
        assert_eq!(spec.args, expected);
        let names: Vec<_> = spec.env.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
    }
}
