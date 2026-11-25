//! Notes and banners: a tinted row with an icon, for messages inside a card
//! and for the notices under the top bar.

use gpui::{
    AnyElement, App, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    RenderOnce, Styled, Window, div, px,
};

use crate::components::ClickHandler;
use crate::components::button::{Button, ButtonKind};
use crate::icon::{IconName, icon};
use crate::theme::{Theme, TypeStyle, size, theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    Info,
    Error,
    Warning,
}

/// The colours of a kind of note.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NoteColors {
    /// The icon.
    pub accent: Hsla,
    pub fill: Hsla,
    pub line: Hsla,
    pub text: Hsla,
}

pub fn note_colors(kind: NoteKind, t: &Theme) -> NoteColors {
    match kind {
        NoteKind::Info => NoteColors {
            accent: t.amethyst,
            fill: t.amethyst_fill,
            line: t.amethyst_line,
            text: t.amethyst_text,
        },
        NoteKind::Error => NoteColors {
            accent: t.red,
            fill: t.red.alpha(0.10),
            line: t.red.alpha(0.40),
            text: t.text,
        },
        NoteKind::Warning => NoteColors {
            accent: t.amber,
            fill: t.amber.alpha(0.10),
            line: t.amber.alpha(0.40),
            text: t.text,
        },
    }
}

/// The icon a banner of this kind shows.
pub fn default_icon(kind: NoteKind) -> IconName {
    match kind {
        NoteKind::Info => IconName::Info,
        NoteKind::Error => IconName::AlertCircle,
        NoteKind::Warning => IconName::AlertTriangle,
    }
}

#[derive(IntoElement)]
pub struct Note {
    kind: NoteKind,
    icon: IconName,
    content: AnyElement,
}

/// A note: an icon and a message in a tinted, outlined box.
pub fn note(kind: NoteKind, icon: IconName, content: impl IntoElement) -> Note {
    Note {
        kind,
        icon,
        content: content.into_any_element(),
    }
}

impl RenderOnce for Note {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = note_colors(self.kind, theme(cx));
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(10.0))
            .rounded(size::RADIUS_MD)
            .border_1()
            .border_color(colors.line)
            .bg(colors.fill)
            .text_color(colors.text)
            .text_secondary()
            // The icon sits on the first line of text.
            .child(
                div()
                    .flex_none()
                    .h(px(16.0))
                    .flex()
                    .items_center()
                    .text_color(colors.accent)
                    .child(icon(self.icon, colors.accent)),
            )
            .child(div().flex_1().min_w_0().child(self.content))
    }
}

#[derive(IntoElement)]
pub struct Banner {
    id: ElementId,
    kind: NoteKind,
    content: AnyElement,
    actions: Vec<Button>,
    on_close: ClickHandler,
}

/// A notice with a close button and, optionally, actions (secondary buttons).
pub fn banner(
    id: impl Into<ElementId>,
    kind: NoteKind,
    content: impl IntoElement,
    actions: Vec<Button>,
    on_close: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Banner {
    Banner {
        id: id.into(),
        kind,
        content: content.into_any_element(),
        actions,
        on_close: Box::new(on_close),
    }
}

impl RenderOnce for Banner {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = note_colors(self.kind, theme(cx));
        let close = Button::new((self.id.clone(), "close"), "", ButtonKind::Text)
            .icon(IconName::X)
            .small()
            .on_click(self.on_close);
        div()
            .id(self.id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(size::RADIUS_MD)
            .border_1()
            .border_color(colors.line)
            .bg(colors.fill)
            .text_color(colors.text)
            .text_secondary()
            .child(
                div()
                    .flex_none()
                    .text_color(colors.accent)
                    .child(icon(default_icon(self.kind), colors.accent)),
            )
            .child(div().flex_1().min_w_0().child(self.content))
            .children(self.actions)
            .child(close)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_has_its_own_accent() {
        let t = Theme::default();
        assert_eq!(note_colors(NoteKind::Info, &t).accent, t.amethyst);
        assert_eq!(note_colors(NoteKind::Error, &t).accent, t.red);
        assert_eq!(note_colors(NoteKind::Warning, &t).accent, t.amber);
    }

    #[test]
    fn each_kind_has_its_own_icon() {
        assert_eq!(default_icon(NoteKind::Info), IconName::Info);
        assert_eq!(default_icon(NoteKind::Error), IconName::AlertCircle);
        assert_eq!(default_icon(NoteKind::Warning), IconName::AlertTriangle);
    }
}
