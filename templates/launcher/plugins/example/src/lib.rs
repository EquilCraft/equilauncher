//! An example plugin: three of the launcher's hooks in a few lines each. Copy
//! it for a plugin of your own, or delete it and the `.plugin(Example)` line
//! of `src/main.rs`.
//!
//! The launcher calls a hook at each moment of its life; a plugin implements
//! only the hooks it needs. The full list, with when each one runs and on
//! which thread, is in the docs of `equilauncher::Plugin`.

use equilauncher::Plugin;
use equilauncher::equil_api::wire::ProfileInfo;
use equilauncher::equil_core::accounts::{AccountInfo, ActiveAccount};
use equilauncher::equil_core::games::{GameEnd, GameKey};
use equilauncher::equil_ui::app::LauncherModel;
use equilauncher::equil_ui::components::NoteKind;
use equilauncher::equil_ui::plugin::is_crash;
use equilauncher::gpui::Context;

pub struct Example;

impl Plugin for Example {
    /// A banner with the name of the player after each login.
    fn login(
        &self,
        account: &ActiveAccount,
        model: &mut LauncherModel,
        cx: &mut Context<LauncherModel>,
    ) {
        let text = format!("Welcome, {}!", account.info().username);
        model.push_notice(NoteKind::Info, text, None, cx);
    }

    /// The servers sorted by name, whatever order the backend lists them in.
    fn profiles(&self, _account: &AccountInfo, profiles: &mut Vec<ProfileInfo>) {
        sort_by_name(profiles);
    }

    /// A warning when the game closes with an error. A clean exit, a stop by
    /// the player and a cancel are not crashes.
    fn game_ended(
        &self,
        key: &GameKey,
        end: &GameEnd,
        model: &mut LauncherModel,
        cx: &mut Context<LauncherModel>,
    ) {
        if is_crash(end) {
            let text = format!("The game \"{}\" crashed.", key.profile_id);
            model.push_notice(NoteKind::Warning, text, None, cx);
        }
    }
}

/// Orders the servers by name, ignoring case; equal names keep their order.
fn sort_by_name(profiles: &mut [ProfileInfo]) {
    profiles.sort_by_cached_key(|profile| profile.name.to_lowercase());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, name: &str) -> ProfileInfo {
        ProfileInfo {
            id: id.to_owned(),
            name: name.to_owned(),
            description: None,
            version: None,
            test: false,
            maintenance: false,
            maintenance_message: None,
            manifest_url: "https://example.org/".parse().unwrap(),
        }
    }

    #[test]
    fn profiles_are_sorted_by_name_ignoring_case() {
        let mut profiles = vec![
            profile("c", "classic"),
            profile("a", "Arena"),
            profile("b", "Boss rush"),
            profile("a2", "arena"),
        ];
        sort_by_name(&mut profiles);
        let ids: Vec<_> = profiles.iter().map(|p| p.id.as_str()).collect();
        // `Arena` and `arena` are equal names: the backend's order stays.
        assert_eq!(ids, ["a", "a2", "b", "c"]);
    }
}
