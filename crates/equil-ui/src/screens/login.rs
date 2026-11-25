//! Login and the add-account modal (B2-B7, C4). A stub.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What the login steps need between frames.
#[derive(Default)]
pub struct LoginState;

impl LoginState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

/// The login card on [`Route::Login`](crate::app::Route::Login).
pub fn render(_model: &Entity<LauncherModel>, _window: &mut Window, _cx: &mut App) -> AnyElement {
    div().into_any_element()
}

/// The login steps in the modal of [`Overlay::AddAccount`](crate::app::Overlay::AddAccount).
pub fn render_add_account(
    _model: &Entity<LauncherModel>,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    div().into_any_element()
}
