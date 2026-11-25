//! The settings modal and the data-directory move (F1-F6). A stub.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What the settings need between frames.
#[derive(Default)]
pub struct SettingsState;

impl SettingsState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

/// The modal box of [`Overlay::Settings`](crate::app::Overlay::Settings).
pub fn render(_model: &Entity<LauncherModel>, _window: &mut Window, _cx: &mut App) -> AnyElement {
    div().into_any_element()
}
