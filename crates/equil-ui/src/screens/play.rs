//! Play, progress and the game state (E1-E10, G4-G8). A stub.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What Play needs between frames.
#[derive(Default)]
pub struct PlayState;

impl PlayState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

/// The action zone of the main screen: status, Cancel or Close, and Play.
pub fn action_zone(
    _model: &Entity<LauncherModel>,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    div().into_any_element()
}

impl LauncherModel {
    /// Something happened to a game that the player is told once: its end or a
    /// warning about its alt copy.
    pub fn on_game_notice(
        &mut self,
        _notice: equil_core::games::GamesNotice,
        _cx: &mut gpui::Context<Self>,
    ) {
    }
}
