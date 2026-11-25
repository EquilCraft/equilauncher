//! The demo build's backend URL and key pinning (J1, J3). A stub.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What the demo setup needs between frames.
#[derive(Default)]
pub struct DemoState;

impl DemoState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

/// The URL card on [`Route::DemoSetup`](crate::app::Route::DemoSetup).
pub fn render(_model: &Entity<LauncherModel>, _window: &mut Window, _cx: &mut App) -> AnyElement {
    div().into_any_element()
}

impl LauncherModel {
    /// Begins the demo flow: ask for the backend URL, pin its key, connect.
    pub fn demo_start(&mut self, _cx: &mut gpui::Context<Self>) {}
}
