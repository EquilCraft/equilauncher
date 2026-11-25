//! The main screen: top bar, server list, content and optional mods
//! (D1-D6). A stub.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What the main screen needs between frames.
#[derive(Default)]
pub struct MainState;

impl MainState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

impl MainState {
    /// Whether the test servers tab is the open one; the server picked
    /// by default comes from the open tab.
    pub fn test_tab_open(&self) -> bool {
        false
    }
}

/// The whole main window: the top bar and the body.
pub fn render(_model: &Entity<LauncherModel>, _window: &mut Window, _cx: &mut App) -> AnyElement {
    div().into_any_element()
}

impl LauncherModel {
    /// The selected server changed: read what the content shows for it.
    pub fn on_profile_selected(&mut self, _cx: &mut gpui::Context<Self>) {}
}
