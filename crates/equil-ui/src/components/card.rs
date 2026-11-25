//! A card: `surface` with a `line` outline and a 12 px radius.

use gpui::{AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::theme::{size, theme};

#[derive(IntoElement)]
pub struct Card {
    content: AnyElement,
}

/// The box of the login and error cards. Width and padding are the caller's.
pub fn card(content: impl IntoElement) -> Card {
    Card {
        content: content.into_any_element(),
    }
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        div()
            .rounded(size::RADIUS_XL)
            .border_1()
            .border_color(t.line)
            .bg(t.surface)
            .text_color(t.text)
            .child(self.content)
    }
}
