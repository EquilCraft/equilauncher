//! Buttons of §3.7. The Play button belongs to the main screen.

use gpui::{
    App, ClickEvent, CursorStyle, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled,
    Window, div, px,
};

use crate::components::ClickHandler;
use crate::components::spinner::spinner;
use crate::icon::{IconName, icon, icon_hover};
use crate::theme::{Theme, TypeStyle, size, theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Solid gold: the one action that completes or retries a card or dialog.
    Primary,
    /// Gold tint and outline: actions inside messages, empty states, toolbars.
    Secondary,
    /// Outline only: cancel, close, back.
    Ghost,
    /// Red tint and outline: destructive confirmations.
    Danger,
    /// Muted text with an icon, no outline.
    Text,
}

/// Whether a button ignores clicks: disabled, or busy loading.
pub fn is_inert(disabled: bool, loading: bool) -> bool {
    disabled || loading
}

/// Text, fill, outline and hover fill of a kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonColors {
    pub text: Hsla,
    pub fill: Hsla,
    pub line: Hsla,
    pub hover_fill: Hsla,
    pub hover_text: Hsla,
}

pub fn button_colors(kind: ButtonKind, t: &Theme) -> ButtonColors {
    let clear = t.bg.alpha(0.0);
    match kind {
        ButtonKind::Primary => ButtonColors {
            text: t.bg,
            fill: t.gold,
            line: t.gold,
            hover_fill: t.gold_text,
            hover_text: t.bg,
        },
        ButtonKind::Secondary => ButtonColors {
            text: t.gold_text,
            fill: t.gold_tint_7,
            line: t.gold_tint_35,
            hover_fill: t.gold_tint_20,
            hover_text: t.gold_text,
        },
        ButtonKind::Ghost => ButtonColors {
            text: t.text,
            fill: clear,
            line: t.line_strong,
            hover_fill: t.raised,
            hover_text: t.text,
        },
        ButtonKind::Danger => ButtonColors {
            text: t.red,
            fill: t.red.alpha(0.10),
            line: t.red.alpha(0.40),
            hover_fill: t.red.alpha(0.20),
            hover_text: t.red,
        },
        ButtonKind::Text => ButtonColors {
            text: t.muted,
            fill: clear,
            line: clear,
            hover_fill: clear,
            hover_text: t.text,
        },
    }
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    kind: ButtonKind,
    icon: Option<IconName>,
    small: bool,
    full_width: bool,
    disabled: bool,
    loading: bool,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: ButtonKind) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind,
            icon: None,
            small: false,
            full_width: false,
            disabled: false,
            loading: false,
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The 26 px size, with 12 px icons.
    pub fn small(mut self) -> Self {
        self.small = true;
        self
    }

    pub fn full_width(mut self) -> Self {
        self.full_width = true;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows a spinner in place of the icon and ignores clicks.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }

    /// Whether clicks are ignored (disabled or loading).
    pub fn is_inert(&self) -> bool {
        is_inert(self.disabled, self.loading)
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let colors = button_colors(self.kind, theme(cx));
        let icon_size = if self.small {
            size::ICON_SM
        } else {
            size::ICON
        };
        // The icon is an svg and keeps its own colour, so it follows the hover
        // through the button's group.
        let group = SharedString::from(format!("button-{}", self.id));
        let hoverable = !self.disabled && !self.loading;
        let leading = if self.loading {
            Some(spinner(icon_size, colors.text).into_any_element())
        } else {
            self.icon.map(|name| {
                let svg = if hoverable {
                    icon_hover(name, colors.text, colors.hover_text, group.clone())
                } else {
                    icon(name, colors.text)
                };
                svg.size(icon_size).into_any_element()
            })
        };
        let icon_only = self.label.is_empty();

        let mut el = div()
            .id(self.id)
            .group(group)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .h(if self.small {
                size::BUTTON_SM_H
            } else {
                size::BUTTON_H
            })
            .px(match (self.small, icon_only) {
                (true, true) => px(6.0),
                (true, false) => px(10.0),
                (false, true) => px(8.0),
                (false, false) => px(14.0),
            })
            .rounded(if self.small {
                size::RADIUS_SM
            } else {
                size::RADIUS_MD
            })
            .border_1()
            .border_color(colors.line)
            .bg(colors.fill)
            .text_color(colors.text);
        el = if self.small {
            el.text_secondary()
        } else {
            el.text_body()
        }
        .font_weight(FontWeight::MEDIUM);
        if self.full_width {
            el = el.w_full();
        }
        if self.disabled {
            el = el.opacity(0.45).cursor(CursorStyle::OperationNotAllowed);
        } else if self.loading {
            el = el.cursor(CursorStyle::default());
        } else {
            el = el
                .cursor_pointer()
                .hover(move |s| s.bg(colors.hover_fill).text_color(colors.hover_text));
            if let Some(handler) = self.on_click {
                el = el.on_click(move |event, window, cx| handler(event, window, cx));
            }
        }
        el.children(leading)
            .children(Some(self.label).filter(|l| !l.is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_counts_as_disabled() {
        assert!(!is_inert(false, false));
        assert!(is_inert(true, false));
        assert!(is_inert(false, true));
        assert!(is_inert(true, true));
    }

    #[test]
    fn a_loading_button_is_inert() {
        let b = Button::new("b", "Go", ButtonKind::Primary);
        assert!(!b.is_inert());
        assert!(b.loading(true).is_inert());
        assert!(
            Button::new("b", "Go", ButtonKind::Ghost)
                .disabled(true)
                .is_inert()
        );
    }

    #[test]
    fn kinds_follow_the_button_table() {
        let t = Theme::default();
        let primary = button_colors(ButtonKind::Primary, &t);
        assert_eq!(primary.fill, t.gold);
        let secondary = button_colors(ButtonKind::Secondary, &t);
        assert_eq!(secondary.line, t.gold_tint_35);
        let ghost = button_colors(ButtonKind::Ghost, &t);
        assert_eq!(ghost.fill.a, 0.0);
        assert_eq!(ghost.line, t.line_strong);
        let danger = button_colors(ButtonKind::Danger, &t);
        assert_eq!(danger.text, t.red);
        let text = button_colors(ButtonKind::Text, &t);
        assert_eq!(text.text, t.muted);
        assert_eq!(text.line.a, 0.0);
    }
}
