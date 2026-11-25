//! The Linux client-side shell: shadow, rounded corners, resize edges and the
//! tiled states. After Zed's `client_side_decorations` and GPUI's
//! `window_shadow` example.

use gpui::{
    AnyElement, App, Bounds, Corners, CursorStyle, Decorations, Div, HitboxBehavior, IntoElement,
    MouseButton, ParentElement, Pixels, Point, ResizeEdge, Size, Styled, Tiling, Window, canvas,
    div, point, prelude::*, px, transparent_black,
};

use super::{PlatformStyle, platform_style};
use crate::theme::{size as dims, theme};

/// The invisible border that holds the shadow and the resize edges.
pub const SHADOW: Pixels = px(10.0);
/// The width of the visible outline.
const BORDER: Pixels = px(1.0);
/// The shadow's black, at 40 %.
const SHADOW_ALPHA: f32 = 0.4;

/// The resize edge under `pos` in a window of `size`, when the edges are
/// `border` wide. The corners are 1.5 times as large, so they are easy to hit.
pub fn resize_edge(pos: Point<Pixels>, size: Size<Pixels>, border: Pixels) -> Option<ResizeEdge> {
    resize_edge_tiled(pos, size, border, Tiling::default())
}

/// `resize_edge` for a window with tiled sides: a tiled side cannot be
/// resized, and neither can the corners that touch it.
pub fn resize_edge_tiled(
    pos: Point<Pixels>,
    size: Size<Pixels>,
    border: Pixels,
    tiling: Tiling,
) -> Option<ResizeEdge> {
    let inner = Bounds::new(Point::default(), size).inset(border * 1.5);
    if inner.contains(&pos) {
        return None;
    }

    let corner = gpui::size(border * 1.5, border * 1.5);
    let corners = [
        (
            Point::new(px(0.0), px(0.0)),
            tiling.top || tiling.left,
            ResizeEdge::TopLeft,
        ),
        (
            Point::new(size.width - corner.width, px(0.0)),
            tiling.top || tiling.right,
            ResizeEdge::TopRight,
        ),
        (
            Point::new(px(0.0), size.height - corner.height),
            tiling.bottom || tiling.left,
            ResizeEdge::BottomLeft,
        ),
        (
            Point::new(size.width - corner.width, size.height - corner.height),
            tiling.bottom || tiling.right,
            ResizeEdge::BottomRight,
        ),
    ];
    for (origin, blocked, edge) in corners {
        if !blocked && Bounds::new(origin, corner).contains(&pos) {
            return Some(edge);
        }
    }

    if !tiling.top && pos.y < border {
        Some(ResizeEdge::Top)
    } else if !tiling.bottom && pos.y > size.height - border {
        Some(ResizeEdge::Bottom)
    } else if !tiling.left && pos.x < border {
        Some(ResizeEdge::Left)
    } else if !tiling.right && pos.x > size.width - border {
        Some(ResizeEdge::Right)
    } else {
        None
    }
}

fn cursor_for(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// Rounds the corners that are not tiled.
fn round_corners(el: Div, tiling: Tiling) -> Div {
    let radius = dims::RADIUS_LG;
    el.when(!(tiling.top || tiling.left), |el| el.rounded_tl(radius))
        .when(!(tiling.top || tiling.right), |el| el.rounded_tr(radius))
        .when(!(tiling.bottom || tiling.left), |el| el.rounded_bl(radius))
        .when(!(tiling.bottom || tiling.right), |el| el.rounded_br(radius))
}

/// The window's outer shell. On Linux with client-side decorations it adds the
/// shadow, the rounded corners, the outline and the resize edges, and tells the
/// compositor the inset. On the other systems, and when the compositor draws the
/// frame itself, the content stays as it is.
pub fn window_frame(content: AnyElement, window: &mut Window, cx: &mut App) -> AnyElement {
    if platform_style() != PlatformStyle::Linux {
        return content;
    }
    let Decorations::Client { tiling } = window.window_decorations() else {
        window.set_client_inset(px(0.0));
        window.set_client_corner_radii(Corners::default());
        return content;
    };

    let t = *theme(cx);
    let resizable = window.is_resizable();
    window.set_client_inset(SHADOW);
    let radius = |rounded: bool| if rounded { dims::RADIUS_LG } else { px(0.0) };
    window.set_client_corner_radii(Corners {
        top_left: radius(!tiling.top && !tiling.left),
        top_right: radius(!tiling.top && !tiling.right),
        bottom_left: radius(!tiling.bottom && !tiling.left),
        bottom_right: radius(!tiling.bottom && !tiling.right),
    });

    // The edge under the mouse; a change repaints, which sets the cursor.
    let hovered = window.use_keyed_state("equil-frame-edge", cx, |_, _| None::<ResizeEdge>);

    let backdrop = round_corners(div(), tiling)
        .id("equil-window-backdrop")
        .bg(transparent_black())
        .size_full()
        .when(!tiling.top, |el| el.pt(SHADOW))
        .when(!tiling.bottom, |el| el.pb(SHADOW))
        .when(!tiling.left, |el| el.pl(SHADOW))
        .when(!tiling.right, |el| el.pr(SHADOW))
        .when(resizable, |el| {
            let hovered = hovered.clone();
            el.on_mouse_move(move |e, window, cx| {
                let bounds = window.window_bounds().get_bounds().size;
                let edge = resize_edge_tiled(e.position, bounds, SHADOW, tiling);
                if *hovered.read(cx) != edge {
                    hovered.update(cx, |state, cx| {
                        *state = edge;
                        cx.notify();
                    });
                }
            })
            .on_mouse_down(MouseButton::Left, move |e, window, _| {
                let bounds = window.window_bounds().get_bounds().size;
                if let Some(edge) = resize_edge_tiled(e.position, bounds, SHADOW, tiling) {
                    window.start_window_resize(edge);
                }
            })
        });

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
        // The backdrop's resize logic must not see moves over the content.
        .on_mouse_move(|_, _, cx| cx.stop_propagation())
        .child(content);

    backdrop
        .child(shell)
        .when(resizable, |el| {
            el.child(
                canvas(
                    |_, window, _| {
                        window.insert_hitbox(
                            Bounds::new(point(px(0.0), px(0.0)), window.viewport_size()),
                            HitboxBehavior::Normal,
                        )
                    },
                    move |_, hitbox, window, _| {
                        let bounds = window.window_bounds().get_bounds().size;
                        let mouse = window.mouse_position();
                        if let Some(edge) = resize_edge_tiled(mouse, bounds, SHADOW, tiling) {
                            window.set_cursor_style(cursor_for(edge), &hitbox);
                        }
                    },
                )
                .size_full()
                .absolute(),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: Size<Pixels> = Size {
        width: px(960.0),
        height: px(600.0),
    };
    const B: Pixels = px(10.0);

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    fn edge(x: f32, y: f32) -> Option<ResizeEdge> {
        resize_edge(at(x, y), WIN, B)
    }

    #[test]
    fn the_four_corners() {
        assert_eq!(edge(2.0, 2.0), Some(ResizeEdge::TopLeft));
        assert_eq!(edge(958.0, 2.0), Some(ResizeEdge::TopRight));
        assert_eq!(edge(2.0, 598.0), Some(ResizeEdge::BottomLeft));
        assert_eq!(edge(958.0, 598.0), Some(ResizeEdge::BottomRight));
    }

    #[test]
    fn a_corner_reaches_one_and_a_half_borders() {
        assert_eq!(edge(14.0, 14.0), Some(ResizeEdge::TopLeft));
        assert_eq!(edge(16.0, 16.0), None);
        // Along the top edge, past the corner, only the 10 px band counts.
        assert_eq!(edge(14.0, 5.0), Some(ResizeEdge::TopLeft));
        assert_eq!(edge(20.0, 5.0), Some(ResizeEdge::Top));
        assert_eq!(edge(20.0, 12.0), None);
    }

    #[test]
    fn the_four_edges() {
        assert_eq!(edge(480.0, 3.0), Some(ResizeEdge::Top));
        assert_eq!(edge(480.0, 597.0), Some(ResizeEdge::Bottom));
        assert_eq!(edge(3.0, 300.0), Some(ResizeEdge::Left));
        assert_eq!(edge(957.0, 300.0), Some(ResizeEdge::Right));
    }

    #[test]
    fn the_inside_has_no_edge() {
        assert_eq!(edge(480.0, 300.0), None);
        assert_eq!(edge(11.0, 300.0), None);
        assert_eq!(edge(480.0, 589.0), None);
    }

    #[test]
    fn the_band_is_as_wide_as_the_border() {
        assert_eq!(edge(9.9, 300.0), Some(ResizeEdge::Left));
        assert_eq!(edge(10.1, 300.0), None);
        let wide = resize_edge(at(20.0, 300.0), WIN, px(24.0));
        assert_eq!(wide, Some(ResizeEdge::Left));
    }

    #[test]
    fn a_tiled_side_cannot_be_resized() {
        let tiling = Tiling {
            left: true,
            ..Tiling::default()
        };
        let edge = |x, y| resize_edge_tiled(at(x, y), WIN, B, tiling);
        assert_eq!(edge(3.0, 300.0), None);
        assert_eq!(edge(957.0, 300.0), Some(ResizeEdge::Right));
        assert_eq!(edge(480.0, 3.0), Some(ResizeEdge::Top));
        // The corners next to the tiled side are gone as well.
        assert_eq!(edge(2.0, 2.0), Some(ResizeEdge::Top));
        assert_eq!(edge(2.0, 598.0), Some(ResizeEdge::Bottom));
        assert_eq!(edge(958.0, 2.0), Some(ResizeEdge::TopRight));
    }

    #[test]
    fn a_fully_tiled_window_has_no_edges() {
        let tiled = Tiling::tiled();
        for (x, y) in [(2.0, 2.0), (480.0, 3.0), (3.0, 300.0), (958.0, 598.0)] {
            assert_eq!(resize_edge_tiled(at(x, y), WIN, B, tiled), None);
        }
    }

    #[test]
    fn cursors_follow_the_edge_axis() {
        assert_eq!(cursor_for(ResizeEdge::Top), CursorStyle::ResizeUpDown);
        assert_eq!(cursor_for(ResizeEdge::Left), CursorStyle::ResizeLeftRight);
        assert_eq!(
            cursor_for(ResizeEdge::TopLeft),
            CursorStyle::ResizeUpLeftDownRight
        );
        assert_eq!(
            cursor_for(ResizeEdge::BottomLeft),
            CursorStyle::ResizeUpRightDownLeft
        );
    }
}
