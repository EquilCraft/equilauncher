//! Tags: the amber "test", "maintenance" and "Demo" marks and the muted
//! counters.

use gpui::{
    App, Hsla, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div, px,
};

use crate::theme::{Theme, TypeStyle, size, theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagKind {
    /// The "test" mark of a test server.
    Test,
    /// The permanent badge of the demo build.
    Demo,
    /// The "maintenance" mark of a server under maintenance.
    Maintenance,
    /// A number beside a title.
    Count,
}

/// Text, fill and outline of a tag.
pub fn tag_colors(kind: TagKind, t: &Theme) -> (Hsla, Hsla, Hsla) {
    match kind {
        TagKind::Test => (t.amber, t.amber.alpha(0.0), t.amber.alpha(0.40)),
        TagKind::Demo | TagKind::Maintenance => (t.amber, t.amber.alpha(0.14), t.amber.alpha(0.40)),
        TagKind::Count => (t.muted, t.raised, t.line),
    }
}

#[derive(IntoElement)]
pub struct Tag {
    label: SharedString,
    kind: TagKind,
}

pub fn tag(label: impl Into<SharedString>, kind: TagKind) -> Tag {
    Tag {
        label: label.into(),
        kind,
    }
}

impl RenderOnce for Tag {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (fg, fill, line) = tag_colors(self.kind, theme(cx));
        div()
            .flex_none()
            .px(px(6.0))
            .py(px(1.0))
            .rounded(size::RADIUS_SM)
            .border_1()
            .border_color(line)
            .bg(fill)
            .text_color(fg)
            .text_small()
            .child(self.label)
    }
}
