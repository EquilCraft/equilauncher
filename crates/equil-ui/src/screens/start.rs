//! The splash and the start errors (B1, G1-G3). A stub: the connection flow
//! fills it in.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What the start screen needs between frames.
#[derive(Default)]
pub struct StartState;

impl StartState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

/// The splash on [`Route::Starting`](crate::app::Route::Starting), the error
/// card on [`Route::StartFailed`](crate::app::Route::StartFailed).
pub fn render(_model: &Entity<LauncherModel>, _window: &mut Window, _cx: &mut App) -> AnyElement {
    div().into_any_element()
}

impl LauncherModel {
    /// Begins the connection: `connect`, the current account, the profiles. It
    /// runs at start-up and again after the data directory moved.
    pub fn start(&mut self, _cx: &mut gpui::Context<Self>) {}
}
