//! Mapping a mouse position to one of the segments painted this frame.

use gpui::{Bounds, Pixels, Point};

/// A segment painted this frame.
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    pub index: usize,
    pub bounds: Bounds<Pixels>,
}

/// Where a position falls among the slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// On the segment's row: the segment's own layout resolves the offset.
    Inside(usize),
    /// Above the segment, in the gap before it: the segment's start.
    Start(usize),
    /// Below the segment, in the gap after it: the segment's end.
    End(usize),
}

struct Rect {
    index: usize,
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
}

/// Hit-tests by y first, then by x. A position above everything is the start
/// of the first segment; below everything or in a gap between rows it is the
/// end of the segment above.
pub fn locate(slots: &[Slot], at: Point<Pixels>) -> Option<Hit> {
    let rects: Vec<Rect> = slots
        .iter()
        .map(|slot| Rect {
            index: slot.index,
            top: f32::from(slot.bounds.top()),
            bottom: f32::from(slot.bounds.bottom()),
            left: f32::from(slot.bounds.left()),
            right: f32::from(slot.bounds.right()),
        })
        .collect();
    let (x, y) = (f32::from(at.x), f32::from(at.y));

    let on_row = rects.iter().filter(|r| r.top <= y && y < r.bottom);
    let nearest = on_row.min_by(|a, b| distance(a, x).total_cmp(&distance(b, x)));
    if let Some(rect) = nearest {
        return Some(Hit::Inside(rect.index));
    }

    let first = rects
        .iter()
        .min_by(|a, b| a.top.total_cmp(&b.top).then(a.left.total_cmp(&b.left)))?;
    if y < first.top {
        return Some(Hit::Start(first.index));
    }
    // Below a row: the closest row above `y`, the right-most on a tie.
    let above = rects.iter().filter(|r| r.bottom <= y).max_by(|a, b| {
        a.bottom
            .total_cmp(&b.bottom)
            .then(a.left.total_cmp(&b.left))
    })?;
    Some(Hit::End(above.index))
}

fn distance(rect: &Rect, x: f32) -> f32 {
    (rect.left - x).max(x - rect.right).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px, size};

    fn slot(index: usize, x: f32, y: f32, w: f32, h: f32) -> Slot {
        Slot {
            index,
            bounds: Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
        }
    }

    fn rows() -> Vec<Slot> {
        vec![
            slot(5, 10.0, 10.0, 100.0, 20.0),
            slot(6, 10.0, 30.0, 100.0, 20.0),
            slot(8, 10.0, 60.0, 100.0, 20.0),
        ]
    }

    #[test]
    fn inside_a_row_by_y_even_when_x_is_outside() {
        let slots = rows();
        assert_eq!(
            locate(&slots, point(px(50.0), px(35.0))),
            Some(Hit::Inside(6))
        );
        assert_eq!(
            locate(&slots, point(px(500.0), px(35.0))),
            Some(Hit::Inside(6))
        );
        assert_eq!(
            locate(&slots, point(px(-5.0), px(12.0))),
            Some(Hit::Inside(5))
        );
    }

    #[test]
    fn row_edges_belong_to_the_row_below() {
        let slots = rows();
        assert_eq!(
            locate(&slots, point(px(20.0), px(30.0))),
            Some(Hit::Inside(6))
        );
    }

    #[test]
    fn above_everything_is_the_start_of_the_first() {
        let slots = rows();
        assert_eq!(
            locate(&slots, point(px(50.0), px(2.0))),
            Some(Hit::Start(5))
        );
    }

    #[test]
    fn below_everything_is_the_end_of_the_last() {
        let slots = rows();
        assert_eq!(
            locate(&slots, point(px(50.0), px(300.0))),
            Some(Hit::End(8))
        );
    }

    #[test]
    fn a_gap_is_the_end_of_the_row_above() {
        let slots = rows();
        assert_eq!(locate(&slots, point(px(50.0), px(55.0))), Some(Hit::End(6)));
    }

    #[test]
    fn side_by_side_segments_pick_the_nearest_in_x() {
        let slots = vec![
            slot(0, 0.0, 0.0, 40.0, 20.0),
            slot(1, 100.0, 0.0, 40.0, 20.0),
        ];
        assert_eq!(
            locate(&slots, point(px(30.0), px(5.0))),
            Some(Hit::Inside(0))
        );
        assert_eq!(
            locate(&slots, point(px(95.0), px(5.0))),
            Some(Hit::Inside(1))
        );
        assert_eq!(
            locate(&slots, point(px(60.0), px(5.0))),
            Some(Hit::Inside(0))
        );
    }

    #[test]
    fn no_slots_no_hit() {
        assert_eq!(locate(&[], point(px(1.0), px(1.0))), None);
    }
}
