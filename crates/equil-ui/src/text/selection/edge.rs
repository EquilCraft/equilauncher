//! A drag past the edge of a scrolled view: where it selects and how far one
//! step of the autoscroll moves the view.

use gpui::{Bounds, Pixels, Point, point, px};

/// The slowest step: the pointer just past the edge.
const MIN_STEP: f32 = 2.0;
/// The fastest step: the pointer far past the edge.
const MAX_STEP: f32 = 40.0;
/// A pointer this many pixels further past the edge moves the view one pixel
/// more per step.
const PER_PIXEL: f32 = 4.0;

/// The point of `bounds` nearest to `at`: a drag selects only what is on
/// screen, so a pointer past an edge selects up to that edge.
pub fn clamp_into(at: Point<Pixels>, bounds: Bounds<Pixels>) -> Point<Pixels> {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
        return at;
    }
    // A row ends before its bottom pixel (`hit::locate`), so the last row
    // still takes a pointer below the view. A text ends at its right edge, so
    // a pointer right of the view takes the last char shown there.
    point(
        at.x.max(bounds.left()).min(bounds.right()),
        at.y.max(bounds.top()).min(bounds.bottom() - px(1.0)),
    )
}

/// How far one step of the autoscroll moves the view with the pointer at
/// `at`: towards the edge the pointer is past, faster the further past it
/// is. Positive is right and down; zero while the pointer is inside.
pub fn step(at: Point<Pixels>, bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(
        axis_step(at.x, bounds.left(), bounds.right()),
        axis_step(at.y, bounds.top(), bounds.bottom()),
    )
}

fn axis_step(at: Pixels, start: Pixels, end: Pixels) -> Pixels {
    let speed = |past: Pixels| px((f32::from(past) / PER_PIXEL).clamp(MIN_STEP, MAX_STEP));
    if at < start {
        -speed(start - at)
    } else if at >= end {
        speed(at - end)
    } else {
        px(0.0)
    }
}

/// The scroll offset after a step: `offset` (zero or negative, down to
/// `-max`) moved by `step` and kept in range.
pub fn scrolled(offset: Point<Pixels>, max: Point<Pixels>, step: Point<Pixels>) -> Point<Pixels> {
    let axis = |offset: Pixels, max: Pixels, step: Pixels| {
        (offset - step).max(-max.max(px(0.0))).min(px(0.0))
    };
    point(axis(offset.x, max.x, step.x), axis(offset.y, max.y, step.y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn view() -> Bounds<Pixels> {
        Bounds::new(point(px(100.0), px(50.0)), size(px(400.0), px(300.0)))
    }

    #[test]
    fn a_pointer_inside_is_kept_and_one_outside_is_moved_to_the_edge() {
        let inside = point(px(150.0), px(60.0));
        assert_eq!(clamp_into(inside, view()), inside);
        assert_eq!(
            clamp_into(point(px(900.0), px(60.0)), view()),
            point(px(500.0), px(60.0))
        );
        assert_eq!(
            clamp_into(point(px(10.0), px(900.0)), view()),
            point(px(100.0), px(349.0))
        );
        assert_eq!(
            clamp_into(point(px(10.0), px(-5.0)), view()),
            point(px(100.0), px(50.0))
        );
    }

    #[test]
    fn a_view_not_laid_out_yet_keeps_the_pointer() {
        let at = point(px(900.0), px(900.0));
        assert_eq!(clamp_into(at, Bounds::default()), at);
    }

    #[test]
    fn inside_the_view_nothing_scrolls() {
        assert_eq!(
            step(point(px(100.0), px(50.0)), view()),
            point(px(0.0), px(0.0))
        );
        assert_eq!(
            step(point(px(499.0), px(349.0)), view()),
            point(px(0.0), px(0.0))
        );
    }

    #[test]
    fn past_an_edge_the_view_scrolls_towards_it_faster_further_out() {
        // Right: just past it the slowest step, then faster, then capped.
        assert_eq!(step(point(px(500.0), px(60.0)), view()).x, px(2.0));
        assert_eq!(step(point(px(540.0), px(60.0)), view()).x, px(10.0));
        assert_eq!(step(point(px(2000.0), px(60.0)), view()).x, px(40.0));
        // Left, up and down.
        assert_eq!(step(point(px(60.0), px(60.0)), view()).x, px(-10.0));
        assert_eq!(step(point(px(150.0), px(10.0)), view()).y, px(-10.0));
        assert_eq!(step(point(px(150.0), px(390.0)), view()).y, px(10.0));
        // Past a corner: both ways.
        assert_eq!(
            step(point(px(540.0), px(390.0)), view()),
            point(px(10.0), px(10.0))
        );
    }

    #[test]
    fn a_step_never_scrolls_past_the_ends() {
        let max = point(px(300.0), px(1000.0));
        // Right and down make the offset more negative.
        assert_eq!(
            scrolled(point(px(-10.0), px(0.0)), max, point(px(5.0), px(7.0))),
            point(px(-15.0), px(-7.0))
        );
        assert_eq!(
            scrolled(point(px(-298.0), px(-999.0)), max, point(px(5.0), px(5.0))),
            point(px(-300.0), px(-1000.0))
        );
        assert_eq!(
            scrolled(point(px(-2.0), px(-1.0)), max, point(px(-5.0), px(-5.0))),
            point(px(0.0), px(0.0))
        );
        // Nothing to scroll on an axis: it stays at zero.
        assert_eq!(
            scrolled(
                point(px(0.0), px(0.0)),
                point(px(0.0), px(-3.0)),
                point(px(5.0), px(5.0))
            ),
            point(px(0.0), px(0.0))
        );
    }
}
