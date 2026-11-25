//! The modal layer: a flat 70 % black over the window with the content centred.

use gpui::{
    AnyElement, App, ElementId, InteractiveElement as _, IntoElement, MouseButton, ParentElement,
    RenderOnce, Styled, Window, div,
};

use crate::components::Handler;
use crate::theme::theme;

#[derive(IntoElement)]
pub struct ModalOverlay {
    id: ElementId,
    content: AnyElement,
    on_dismiss: Option<Handler>,
}

/// Fills its parent (which must be positioned) and centres `content`. A click
/// beside the content calls `on_dismiss`, when there is one.
pub fn modal_overlay(
    id: impl Into<ElementId>,
    content: impl IntoElement,
    on_dismiss: Option<Handler>,
) -> ModalOverlay {
    ModalOverlay {
        id: id.into(),
        content: content.into_any_element(),
        on_dismiss,
    }
}

impl RenderOnce for ModalOverlay {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut backdrop = div()
            .id(self.id)
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme(cx).overlay)
            // Nothing behind the layer gets the mouse.
            .occlude();
        if let Some(on_dismiss) = self.on_dismiss {
            backdrop = backdrop.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                on_dismiss(window, cx)
            });
        }
        // The content occludes the backdrop, so a click on it never dismisses.
        backdrop.child(div().occlude().child(self.content))
    }
}
