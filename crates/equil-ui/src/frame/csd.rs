//! The Linux client-side shell: shadow, rounded corners and the tiled states.
//! After Zed's `client_side_decorations` and GPUI's `window_shadow` example.
//! The window has one fixed size, so there are no resize edges.

use gpui::{
    AnyElement, App, Corners, CursorStyle, Decorations, Div, IntoElement, ParentElement, Pixels,
    Styled, Tiling, Window, div, prelude::*, px, transparent_black,
};

use super::{PlatformStyle, frame_resize, platform_style};
use crate::theme::{size as dims, theme};

/// The invisible border that holds the shadow.
pub const SHADOW: Pixels = px(10.0);
/// The width of the visible outline.
const BORDER: Pixels = px(1.0);
/// What the shell adds around the content on each side: the shadow inset and
/// the outline.
pub const FRAME_EDGE: Pixels = px(11.0);
/// The shadow's black, at 40 %.
const SHADOW_ALPHA: f32 = 0.4;

/// Rounds the corners that are not tiled.
fn round_corners(el: Div, tiling: Tiling) -> Div {
    let radius = dims::RADIUS_LG;
    el.when(!(tiling.top || tiling.left), |el| el.rounded_tl(radius))
        .when(!(tiling.top || tiling.right), |el| el.rounded_tr(radius))
        .when(!(tiling.bottom || tiling.left), |el| el.rounded_bl(radius))
        .when(!(tiling.bottom || tiling.right), |el| el.rounded_br(radius))
}

/// The content at its fixed size, at the top left; a window manager that gives
/// a larger area shows the background around it.
fn fixed_content(content: AnyElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(dims::WINDOW_W)
        .h(dims::WINDOW_H)
        .overflow_hidden()
        .child(content)
}

/// The window's outer shell. On Linux with client-side decorations it adds the
/// shadow, the rounded corners and the outline, and tells the compositor the
/// inset. The content is always `WINDOW_W × WINDOW_H` at the top left. On the
/// other systems the content stays as it is: the window has exactly its size.
pub fn window_frame(content: AnyElement, window: &mut Window, cx: &mut App) -> AnyElement {
    if platform_style() != PlatformStyle::Linux {
        return content;
    }
    let t = *theme(cx);
    let decorations = window.window_decorations();
    if let Some(new_size) = frame_resize(window.viewport_size(), decorations) {
        window.resize(new_size);
    }
    let Decorations::Client { tiling } = decorations else {
        window.set_client_inset(px(0.0));
        window.set_client_corner_radii(Corners::default());
        return div()
            .size_full()
            .bg(t.bg)
            .child(fixed_content(content))
            .into_any_element();
    };

    window.set_client_inset(SHADOW);
    let radius = |rounded: bool| if rounded { dims::RADIUS_LG } else { px(0.0) };
    window.set_client_corner_radii(Corners {
        top_left: radius(!tiling.top && !tiling.left),
        top_right: radius(!tiling.top && !tiling.right),
        bottom_left: radius(!tiling.bottom && !tiling.left),
        bottom_right: radius(!tiling.bottom && !tiling.right),
    });

    let backdrop = round_corners(div(), tiling)
        .id("equil-window-backdrop")
        .bg(transparent_black())
        .size_full()
        .when(!tiling.top, |el| el.pt(SHADOW))
        .when(!tiling.bottom, |el| el.pb(SHADOW))
        .when(!tiling.left, |el| el.pl(SHADOW))
        .when(!tiling.right, |el| el.pr(SHADOW));

    let shell = round_corners(div(), tiling)
        .cursor(CursorStyle::Arrow)
        .size_full()
        .overflow_hidden()
        .bg(t.bg)
        .border_color(t.line_strong)
        .when(!tiling.top, |el| el.border_t(BORDER))
        .when(!tiling.bottom, |el| el.border_b(BORDER))
        .when(!tiling.left, |el| el.border_l(BORDER))
        .when(!tiling.right, |el| el.border_r(BORDER))
        .when(!tiling.is_tiled(), |el| {
            el.shadow(vec![
                gpui::BoxShadow::new(
                    px(0.0),
                    px(0.0),
                    gpui::Hsla {
                        h: 0.0,
                        s: 0.0,
                        l: 0.0,
                        a: SHADOW_ALPHA,
                    },
                )
                .blur_radius(SHADOW / 2.0),
            ])
        })
        .child(fixed_content(content));

    backdrop.child(shell).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_edge_is_the_shadow_and_the_outline() {
        assert_eq!(FRAME_EDGE, SHADOW + BORDER);
    }
}
