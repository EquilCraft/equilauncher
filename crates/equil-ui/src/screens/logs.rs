//! The logs view (E11-E14, E16). A stub.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What the logs view needs between frames.
#[derive(Default)]
pub struct LogsState;

impl LogsState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

/// The whole window on [`Route::Logs`](crate::app::Route::Logs).
pub fn render(_model: &Entity<LauncherModel>, _window: &mut Window, _cx: &mut App) -> AnyElement {
    div().into_any_element()
}
