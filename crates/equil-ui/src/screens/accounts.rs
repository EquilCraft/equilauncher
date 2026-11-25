//! The account chip and the switcher popover (C1-C3). A stub.

use gpui::{AnyElement, App, Entity, IntoElement, Window, div};

use crate::app::LauncherModel;
use crate::text::selection::SelectionArea;

/// What the switcher needs between frames.
#[derive(Default)]
pub struct AccountsState;

impl AccountsState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        None
    }
}

/// The chip in the top bar.
pub fn account_chip(
    _model: &Entity<LauncherModel>,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    div().into_any_element()
}

/// The popover under the chip, already positioned, for
/// [`Overlay::Accounts`](crate::app::Overlay::Accounts).
pub fn render_popover(
    _model: &Entity<LauncherModel>,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    div().into_any_element()
}
