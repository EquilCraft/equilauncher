//! Helpers of the gpui tests of the texts: clicks as the platform counts
//! them.

use gpui::{
    Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, Pixels, Point, VisualTestContext,
};

/// A left press and release at `position`, the `count`-th click in a row.
pub(crate) fn click(
    cx: &mut VisualTestContext,
    position: Point<Pixels>,
    count: usize,
    modifiers: Modifiers,
) {
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers,
        click_count: count,
    });
}

/// `count` left clicks in a row at `position`: a double click is 2.
pub(crate) fn clicks(cx: &mut VisualTestContext, position: Point<Pixels>, count: usize) {
    for n in 1..=count {
        click(cx, position, n, Modifiers::none());
    }
}
