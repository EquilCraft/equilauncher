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
    /// screen.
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
}
