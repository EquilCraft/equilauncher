//! The dialog box: 400 px, `surface_2`, a stronger outline and one shadow.

use gpui::{
    AnyElement, App, BoxShadow, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    Window, black, div, point, px,
};

use crate::components::NoteKind;
use crate::components::button::Button;
use crate::components::note::note_colors;
use crate::icon::{IconName, icon};
use crate::theme::{TypeStyle, size, theme};

#[derive(IntoElement)]
pub struct Dialog {
    title: SharedString,
    icon: Option<(IconName, NoteKind)>,
    body: AnyElement,
    footer: Vec<Button>,
}

/// A dialog with a title (and a tinted icon tile), a body and a footer. The
/// primary or danger button goes last, so it ends up rightmost.
pub fn dialog(
    title: impl Into<SharedString>,
    icon: Option<(IconName, NoteKind)>,
    body: impl IntoElement,
    footer: Vec<Button>,
) -> Dialog {
    Dialog {
        title: title.into(),
        icon,
        body: body.into_any_element(),
        footer,
    }
}

impl RenderOnce for Dialog {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = theme(cx);
        let tile = self.icon.map(|(name, kind)| {
            let colors = note_colors(kind, t);
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(32.0))
                .rounded(size::RADIUS_MD)
                .border_1()
                .border_color(colors.line)
                .bg(colors.fill)
                .text_color(colors.accent)
                .child(icon(name, colors.accent).size(size::ICON_LG))
        });
        let footer = (!self.footer.is_empty()).then(|| {
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(size::GRID)
                .children(self.footer)
        });
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .w(size::DIALOG_W)
            .p(size::DIALOG_PAD)
            .rounded(size::RADIUS_XL)
            .border_1()
            .border_color(t.line_strong)
            .bg(t.surface_2)
            .text_color(t.text)
            .shadow(vec![BoxShadow {
                color: black().alpha(0.6),
                offset: point(px(0.0), px(12.0)),
                blur_radius: px(32.0),
                spread_radius: px(0.0),
                inset: false,
            }])
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .children(tile)
                    .child(div().text_dialog_title().child(self.title)),
            )
            .child(div().text_body().child(self.body))
            .children(footer)
    }
}
