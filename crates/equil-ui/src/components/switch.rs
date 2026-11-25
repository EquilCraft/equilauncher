//! The switch of the mod rows: 30 x 16, a gold track when on.

use gpui::{
    App, CursorStyle, ElementId, InteractiveElement as _, IntoElement, ParentElement, RenderOnce,
    StatefulInteractiveElement as _, Styled, Window, div, px,
};

use crate::theme::{size, theme};

/// The gap between the track's edge and the thumb.
const INSET: f32 = 2.0;

type ToggleHandler = Box<dyn Fn(bool, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    on: bool,
    disabled: bool,
    on_toggle: ToggleHandler,
}

/// A switch; `on_toggle` gets the value the click asks for.
pub fn switch(
    id: impl Into<ElementId>,
    on: bool,
    disabled: bool,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Switch {
    Switch {
        id: id.into(),
        on,
        disabled,
        on_toggle: Box::new(on_toggle),
    }
}

impl RenderOnce for Switch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let thumb = size::SWITCH_H - px(INSET * 2.0);
        let (track, line, knob) = if self.on {
            (t.gold, t.gold, t.bg)
        } else {
            (t.raised, t.line_strong, t.muted)
        };
        let mut el = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .w(size::SWITCH_W)
            .h(size::SWITCH_H)
            .px(px(INSET))
            .rounded(size::SWITCH_H)
            .bg(track)
            .border_1()
            .border_color(line)
            .child(div().size(thumb - px(2.0)).rounded_full().bg(knob));
        if self.on {
            el = el.justify_end();
        }
        if self.disabled {
            el.opacity(0.45).cursor(CursorStyle::OperationNotAllowed)
        } else {
            let next = !self.on;
            let handler = self.on_toggle;
            el.cursor_pointer()
                .on_click(move |_, window, cx| handler(next, window, cx))
        }
    }
}
