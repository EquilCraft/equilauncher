//! Play, progress and the game state (E1-E10, E15, G4-G8, G11): the action
//! zone of the main screen and what the player is told when a game ends.

mod render;
mod result;
mod view;

use std::collections::HashSet;
use std::rc::Rc;

use equil_core::alt::AltWarning;
use equil_core::games::{GameEnd, GameKey, GamesError, GamesNotice};
use equil_core::instance::{InstanceError, PlayRequest};
use equil_core::launch::LaunchError;
use equil_format::contacts::Contacts;
use equil_format::platform::Platform;
use gpui::{AnyElement, App, Context, Entity, SharedString, Window};
use gpui_tokio::Tokio;

use crate::app::{CopySource, DialogSpec, LauncherModel, ModelAction};
use crate::components::{ButtonKind, DialogContent, NoteKind};
use crate::i18n::{Arg, t, t_args};
use crate::text::selection::SelectionArea;

pub use render::{others_line, size_pair};
pub use result::{DialogShape, ResultKind, dialog_shape, end_details, result_kind};
pub use view::{Busy, PlayButton, PlayView, Player, Side, Status, join_names, play_view};

/// What Play needs between frames.
#[derive(Default)]
pub struct PlayState {
    /// The texts of the action zone.
    area: Option<Entity<SelectionArea>>,
    /// The games whose last exit was an error (E9) and whose Play has not
    /// started again.
    exit_errors: HashSet<GameKey>,
    /// The games the player cancelled that have not ended yet: the zone shows
    /// Play for them at once.
    cancelling: HashSet<GameKey>,
    /// The games whose Play was clicked while their cancel was still
    /// returning: it starts when the cancel ends.
    queued: HashSet<GameKey>,
}

impl PlayState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }

    fn area_or_create(&mut self, cx: &mut Context<LauncherModel>) -> Entity<SelectionArea> {
        self.area
            .get_or_insert_with(|| SelectionArea::new(cx))
            .clone()
    }

    /// Whether the player cancelled this pair's game and it is still ending.
    pub fn is_cancelling(&self, key: &GameKey) -> bool {
        self.cancelling.contains(key)
    }

    /// Whether the E9 line shows for this pair.
    pub fn exit_error_shown(&self, key: &GameKey) -> bool {
        self.exit_errors.contains(key)
    }
}

/// Whether a Play clicked during a cancel starts now that the game has ended:
/// only after the cancel itself, and only while the player still looks at
/// the same account and server.
fn queued_play_starts(end: &GameEnd, same_account: bool, same_server: bool) -> bool {
    matches!(end, GameEnd::Cancelled) && same_account && same_server
}

/// The action zone of the main screen: status, Cancel or Close, and Play.
pub fn action_zone(model: &Entity<LauncherModel>, window: &mut Window, cx: &mut App) -> AnyElement {
    render::action_zone(model, window, cx)
}

impl LauncherModel {
    /// The pair of the selected server and the current account.
    pub fn selected_key(&self) -> Option<GameKey> {
        Some(GameKey {
            profile_id: self.selected.clone()?,
            account: self.current.as_ref()?.info().uuid,
        })
    }

    /// Play on the selected server for the current account.
    pub fn play(&mut self, cx: &mut Context<Self>) {
        if let Some(profile_id) = self.selected.clone() {
            self.start_play(&profile_id, cx);
        }
    }

    fn start_play(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        if !self.update_ready {
            return;
        }
        let (Some(games), Some(account)) = (
            self.core.as_ref().map(|core| core.games.clone()),
            self.current.clone(),
        ) else {
            return;
        };
        let Some(profile) = self.profiles.iter().find(|p| p.id == profile_id) else {
            return;
        };
        let key = GameKey {
            profile_id: profile.id.clone(),
            account: account.info().uuid,
        };
        let request = PlayRequest {
            profile_id: profile.id.clone(),
            mods: self
                .settings
                .mods
                .get(&profile.id)
                .cloned()
                .unwrap_or_default(),
            max_memory_mib: self.ram.clamp(self.settings.ram_mib),
        };
        let name = profile.name.clone();
        let handle = Tokio::handle(cx);
        match games.start(&handle, account, request, name, self.settings.debug) {
            Ok(()) => {
                self.play.exit_errors.remove(&key);
                self.play.cancelling.remove(&key);
            }
            // A click that arrives while a cancel is still returning waits for
            // the cancel to end (`game_ended` starts it); `cancelling` stays
            // set. Any other click on a running game is dropped.
            Err(GamesError::AlreadyStarted) => {
                if self.play.cancelling.contains(&key) {
                    self.play.queued.insert(key);
                }
            }
        }
        cx.notify();
    }

    /// Q11: stops this game's sync; finished files and `.part` files stay.
    pub fn cancel_play(&mut self, cx: &mut Context<Self>) {
        if let (Some(core), Some(key)) = (&self.core, self.selected_key()) {
            core.games.cancel(&key);
            self.play.cancelling.insert(key);
            cx.notify();
        }
    }

    /// Closes the game of the current account on the selected server.
    pub fn close_game(&mut self, _cx: &mut Context<Self>) {
        if let (Some(core), Some(key)) = (&self.core, self.selected_key()) {
            core.games.stop(&key);
        }
    }

    /// Play again after a failure, unless the player moved to another account.
    fn retry_play(&mut self, key: &GameKey, cx: &mut Context<Self>) {
        let same = self
            .current
            .as_ref()
            .is_some_and(|account| account.info().uuid == key.account);
        if same {
            self.start_play(&key.profile_id, cx);
        }
    }

    /// Something happened to a game that the player is told once: its end or a
    /// warning about its alt copy.
    pub fn on_game_notice(&mut self, notice: GamesNotice, cx: &mut Context<Self>) {
        match notice {
            GamesNotice::AltWarning { warning, .. } => match warning {
                AltWarning::LinksUnsupported => {
                    let text = t(cx, "play-notice-links");
                    self.push_notice(NoteKind::Info, text, None, cx);
                }
            },
            GamesNotice::Ended { key, end } => self.game_ended(key, &end, cx),
        }
    }

    fn game_ended(&mut self, key: GameKey, end: &GameEnd, cx: &mut Context<Self>) {
        let config = Rc::clone(&self.config);
        for plugin in &config.plugins {
            plugin.game_ended(&key, end, self, cx);
        }
        let kind = result_kind(end);
        self.play.cancelling.remove(&key);
        let queued = self.play.queued.remove(&key);
        let same_account = self
            .current
            .as_ref()
            .is_some_and(|account| account.info().uuid == key.account);
        let same_server = self.selected.as_deref() == Some(key.profile_id.as_str());
        let start_queued = queued && queued_play_starts(end, same_account, same_server);
        let profile_id = key.profile_id.clone();
        match &kind {
            ResultKind::Nothing | ResultKind::AlreadyPlaying => {}
            ResultKind::ExitError => {
                self.play.exit_errors.insert(key);
                cx.notify();
            }
            ResultKind::SessionExpired => self.session_ended(key.account, cx),
            _ => {
                // The run log holds every launcher error with its details.
                tracing::warn!("play of {} failed: {}", key.profile_id, end_details(end));
                if kind == ResultKind::ProfileUnavailable {
                    self.reload_profiles(cx);
                }
                self.show_result(&key, &kind, end, cx);
            }
        }
        if start_queued {
            self.start_play(&profile_id, cx);
        }
    }

    /// The dialog of a Play error (G4-G8 and the others).
    fn show_result(
        &mut self,
        key: &GameKey,
        kind: &ResultKind,
        end: &GameEnd,
        cx: &mut Context<Self>,
    ) {
        let Some(shape) = dialog_shape(kind) else {
            return;
        };
        let body = match kind {
            ResultKind::Backend(message) => SharedString::from(message.clone()),
            ResultKind::NoJava => self.no_java_body(end, cx),
            _ => t(cx, &format!("play-{}-body", shape.key)),
        };
        let contacts = shape.contacts.then(|| self.error_contacts(end));
        let details = shape.details.then(|| SharedString::from(end_details(end)));
        let ok = (t(cx, "play-ok"), ButtonKind::Ghost);
        let (buttons, actions) = if shape.retry {
            let retry: ModelAction = {
                let key = key.clone();
                Rc::new(move |model, cx| model.retry_play(&key, cx))
            };
            (
                vec![
                    (t(cx, "play-close"), ButtonKind::Ghost),
                    (t(cx, "play-retry"), ButtonKind::Primary),
                ],
                vec![None, Some(retry)],
            )
        } else {
            (vec![ok], vec![None])
        };
        let copy = match kind {
            // A game that was stopped for tampering copies its own console.
            ResultKind::Tampered
                if self
                    .games
                    .iter()
                    .any(|game| game.key == *key && game.log.is_some()) =>
            {
                CopySource::GameLog(key.clone())
            }
            _ => CopySource::RunLog,
        };
        let content = DialogContent {
            icon: Some(shape.icon),
            title: t(cx, &format!("play-{}-title", shape.key)),
            body: vec![body],
            pairs: Vec::new(),
            contacts,
            details,
            buttons,
        };
        self.show_dialog(
            DialogSpec {
                content,
                copy,
                actions,
            },
            cx,
        );
    }

    /// G4: names the system the manifest has no Java for.
    fn no_java_body(&self, end: &GameEnd, cx: &App) -> SharedString {
        let platform = match end {
            GameEnd::Failed(error) => match error.as_ref() {
                InstanceError::NoJava { platform, .. }
                | InstanceError::Launch(LaunchError::NoJava { platform }) => Some(*platform),
                _ => None,
            },
            _ => None,
        };
        let Some(Platform { os, arch }) = platform else {
            return t(cx, "play-failed-body");
        };
        let os = t(cx, &format!("play-os-{}", os.as_str()));
        let arch = t(cx, &format!("play-arch-{}", arch.as_str()));
        t_args(
            cx,
            "play-no-java-body",
            &[("os", Arg::Str(os)), ("arch", Arg::Str(arch))],
        )
    }

    /// The admin's contacts for a Play error: the manifest's own when the
    /// error carries them, else the last verified manifest's.
    fn error_contacts(&self, end: &GameEnd) -> Contacts {
        if let GameEnd::Failed(error) = end
            && let InstanceError::NoJava { contacts, .. } = error.as_ref()
            && !contacts.is_empty()
        {
            return contacts.clone();
        }
        self.last_contacts()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use equil_core::game::GameExit;
    use uuid::Uuid;

    use super::*;
    use crate::app::test_support::{self, Recorder, lines};

    #[test]
    fn a_queued_play_starts_only_after_a_cancel_for_the_same_account_and_server() {
        let exited = GameEnd::Exited(GameExit {
            code: Some(0),
            tampered: None,
            stopped: false,
            session_ok: true,
        });
        let failed = GameEnd::Failed(Arc::new(InstanceError::ProfileUnavailable));
        assert!(queued_play_starts(&GameEnd::Cancelled, true, true));
        assert!(!queued_play_starts(&GameEnd::Cancelled, false, true));
        assert!(!queued_play_starts(&GameEnd::Cancelled, true, false));
        assert!(!queued_play_starts(&GameEnd::Cancelled, false, false));
        for end in [&exited, &failed] {
            assert!(!queued_play_starts(end, true, true));
        }
    }

    /// A game the launcher stopped for tampering: it has a dialog of its own.
    fn tampered() -> GameEnd {
        GameEnd::Exited(GameExit {
            code: None,
            tampered: Some(std::path::PathBuf::from("mods/a.jar")),
            stopped: false,
            session_ok: true,
        })
    }

    #[gpui::test]
    fn game_ended_runs_the_hooks_in_order_before_the_launchers_own_result(
        cx: &mut gpui::TestAppContext,
    ) {
        let (plugins, log) = Recorder::plugins(&["first", "second"]);
        let (_dir, model) = test_support::model(cx, plugins);
        let key = GameKey {
            profile_id: "main".to_owned(),
            account: Uuid::nil(),
        };

        model.update(cx, |model, cx| model.game_ended(key, &tampered(), cx));

        // No dialog while the hooks run; the result's dialog comes after them.
        assert_eq!(
            lines(&log),
            [
                "first game_ended main dialogs=0",
                "second game_ended main dialogs=0"
            ]
        );
        assert_eq!(model.read_with(cx, |model, _| model.dialogs.len()), 1);
    }
}
