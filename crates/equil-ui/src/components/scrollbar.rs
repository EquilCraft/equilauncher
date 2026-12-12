//! The scrollbars of a scrolled view: per axis that scrolls, a thin thumb in
//! the parent's padding beside the view. The thumb can be dragged, and a
//! press elsewhere on its track moves it there, centred on the pointer. The
//! bars show while the pointer moves over the parent, a wheel turns over it,
//! a bar is hovered or dragged, or the view keeps them (as while a selection
//! is dragged), and fade out a second later, or just go with reduced motion.
//! A view that does not scroll shows none and starts no timer.
//!
//! The bars are one canvas over the whole parent, put before the view among
//! its children. That order matters: mouse listeners run their capture phase
//! in paint order, so a press on a bar is taken and stopped before the texts
//! of the view see it, which would clear their selection.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    App, Axis, Bounds, Canvas, DispatchPhase, Hitbox, HitboxBehavior, Hsla, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollEvent,
    ScrollHandle, Styled as _, Task, Window, canvas, fill, point, px,
};

use crate::theme::Theme;

/// The width of a thumb across its axis.
const THICKNESS: Pixels = px(6.0);
/// The shortest thumb, for a view much longer than its track.
const MIN_THUMB: Pixels = px(24.0);
/// How long the bars stay after the last activity.
const SHOW_FOR: Duration = Duration::from_secs(1);
/// How long they take to fade out then.
const FADE: Duration = Duration::from_millis(200);

/// What the bars of one view keep between frames.
#[derive(Clone, Default)]
pub struct Scrollbars(Rc<RefCell<State>>);

#[derive(Default)]
struct State {
    /// The bar whose thumb is being dragged.
    drag: Option<Drag>,
    /// The bar whose track is under the pointer.
    hovered: Option<Axis>,
    /// The bars were held on screen at the last paint.
    held: bool,
    /// The last activity: the bars show until [`SHOW_FOR`] after it.
    shown_at: Option<Instant>,
    /// Wakes the window when the bars start to fade.
    hide: Option<Task<()>>,
    /// The platform asks for reduced motion: the bars go without fading.
    reduce_motion: bool,
}

#[derive(Clone, Copy)]
struct Drag {
    axis: Axis,
    /// Where the pointer holds the thumb, from the thumb's start.
    grab: Pixels,
}

impl State {
    /// An activity: the bars show for [`SHOW_FOR`] from `now`. `true` when
    /// they were not fully shown, so the window must be drawn again.
    fn show(&mut self, now: Instant) -> bool {
        let was = self.opacity_at(now);
        self.shown_at = Some(now);
        was < 1.0
    }

    /// The opacity of the bars at a paint at `now`, with `held` whether the
    /// pointer, a drag or the view holds them. A hold that just ended counts
    /// as an activity now.
    fn paint_opacity(&mut self, held: bool, now: Instant) -> f32 {
        if held || self.held {
            self.shown_at = Some(now);
        }
        self.held = held;
        self.opacity_at(now)
    }

    fn opacity_at(&self, now: Instant) -> f32 {
        if self.held {
            return 1.0;
        }
        let fade = if self.reduce_motion {
            Duration::ZERO
        } else {
            FADE
        };
        opacity(
            self.shown_at.map(|at| now.saturating_duration_since(at)),
            fade,
        )
    }

    /// How long until the bars start to fade; `None` when they never will
    /// without another activity.
    fn until_fade(&self, now: Instant) -> Option<Duration> {
        if self.held {
            return None;
        }
        let fade_at = self.shown_at? + SHOW_FOR;
        Some(fade_at.saturating_duration_since(now))
    }
}

/// The opacity of bars last shown `since` ago: whole for [`SHOW_FOR`], then
/// fading out over `fade`; nothing when they were never shown.
pub fn opacity(since: Option<Duration>, fade: Duration) -> f32 {
    let Some(since) = since else {
        return 0.0;
    };
    let Some(fading) = since.checked_sub(SHOW_FOR) else {
        return 1.0;
    };
    if fading >= fade {
        return 0.0;
    }
    1.0 - fading.as_secs_f32() / fade.as_secs_f32()
}

/// The thumb on a track `track` long, for a view `view` long that scrolls by
/// up to `max` and is scrolled to `offset` (zero or negative): its start on
/// the track and its length. `None` when the view does not scroll.
pub fn thumb(track: Pixels, view: Pixels, max: Pixels, offset: Pixels) -> Option<(Pixels, Pixels)> {
    if max <= px(0.0) || track <= px(0.0) {
        return None;
    }
    let share = f32::from(view) / f32::from(view + max);
    let len = (track * share).max(MIN_THUMB).min(track);
    let progress = (-f32::from(offset) / f32::from(max)).clamp(0.0, 1.0);
    Some(((track - len) * progress, len))
}

/// The offset that puts the start of a thumb `len` long at `start` on a track
/// `track` long, for a view that scrolls by up to `max`.
pub fn offset_at(track: Pixels, len: Pixels, max: Pixels, start: Pixels) -> Pixels {
    let room = track - len;
    if room <= px(0.0) {
        return px(0.0);
    }
    -(max * (f32::from(start) / f32::from(room)).clamp(0.0, 1.0))
}

/// One bar as it is drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub axis: Axis,
    /// The strip of the parent's padding beside the view along this axis.
    pub track: Bounds<Pixels>,
    pub thumb: Bounds<Pixels>,
    /// How far the view scrolls along this axis.
    pub max: Pixels,
}

impl Bar {
    fn along(&self, at: Point<Pixels>) -> Pixels {
        along(self.axis, at) - along(self.axis, self.track.origin)
    }

    fn track_len(&self) -> Pixels {
        along_size(self.axis, self.track)
    }

    fn thumb_start(&self) -> Pixels {
        along(self.axis, self.thumb.origin) - along(self.axis, self.track.origin)
    }

    fn thumb_len(&self) -> Pixels {
        along_size(self.axis, self.thumb)
    }

    /// The scroll offset along this axis with the thumb's start at `start`.
    fn offset_for(&self, start: Pixels) -> Pixels {
        offset_at(self.track_len(), self.thumb_len(), self.max, start)
    }
}

fn along(axis: Axis, at: Point<Pixels>) -> Pixels {
    match axis {
        Axis::Horizontal => at.x,
        Axis::Vertical => at.y,
    }
}

fn along_size(axis: Axis, bounds: Bounds<Pixels>) -> Pixels {
    match axis {
        Axis::Horizontal => bounds.size.width,
        Axis::Vertical => bounds.size.height,
    }
}

/// The bars of a view at `view` inside a parent at `parent`, scrolled to
/// `offset` of at most `max`: the vertical one in the padding right of the
/// view, the horizontal one in the padding below it. An axis that does not
/// scroll, or has no padding for its bar, has none.
pub fn bars(
    parent: Bounds<Pixels>,
    view: Bounds<Pixels>,
    offset: Point<Pixels>,
    max: Point<Pixels>,
) -> Vec<Bar> {
    let mut bars = Vec::with_capacity(2);
    let right = Bounds::from_corners(view.top_right(), point(parent.right(), view.bottom()));
    if right.size.width > px(0.0)
        && let Some((start, len)) = thumb(right.size.height, view.size.height, max.y, offset.y)
    {
        let x = right.left() + (right.size.width - THICKNESS) / 2.0;
        bars.push(Bar {
            axis: Axis::Vertical,
            track: right,
            thumb: Bounds::new(point(x, right.top() + start), gpui::size(THICKNESS, len)),
            max: max.y,
        });
    }
    let below = Bounds::from_corners(view.bottom_left(), point(view.right(), parent.bottom()));
    if below.size.height > px(0.0)
        && let Some((start, len)) = thumb(below.size.width, view.size.width, max.x, offset.x)
    {
        let y = below.top() + (below.size.height - THICKNESS) / 2.0;
        bars.push(Bar {
            axis: Axis::Horizontal,
            track: below,
            thumb: Bounds::new(point(below.left() + start, y), gpui::size(len, THICKNESS)),
            max: max.x,
        });
    }
    bars
}

/// `offset` with its coordinate along `axis` set to `value`.
fn with_axis(offset: Point<Pixels>, axis: Axis, value: Pixels) -> Point<Pixels> {
    match axis {
        Axis::Horizontal => point(value, offset.y),
        Axis::Vertical => point(offset.x, value),
    }
}

/// The scrollbars of the view that `handle` tracks, drawn in the padding of
/// the parent around it. Put it first among the parent's children (see the
/// module docs); it covers the whole parent. `keep` holds the bars on
/// screen.
pub fn scrollbars(
    handle: &ScrollHandle,
    bars: &Scrollbars,
    keep: bool,
    t: &Theme,
) -> Canvas<Hitbox> {
    let (handle, state, t) = (handle.clone(), bars.0.clone(), *t);
    canvas(
        |parent, window, _| window.insert_hitbox(parent, HitboxBehavior::Normal),
        move |parent, hitbox, window, cx| {
            // The view was laid out and scrolled before this paint, in the
            // prepaint of the whole frame.
            let drawn = self::bars(
                parent,
                handle.bounds(),
                handle.offset(),
                handle.max_offset(),
            );
            if drawn.is_empty() {
                // Nothing scrolls: no bar to hover, drag or fade, so no timer.
                *state.borrow_mut() = State::default();
                listen(&state, &handle, &hitbox, window);
                return;
            }
            let now = cx.background_executor().now();
            let alpha = {
                let mut state = state.borrow_mut();
                state.reduce_motion = cx.reduce_motion();
                let held = keep || state.drag.is_some() || state.hovered.is_some();
                state.paint_opacity(held, now)
            };
            if alpha > 0.0 {
                let active = {
                    let state = state.borrow();
                    state.drag.map(|drag| drag.axis).or(state.hovered)
                };
                for bar in &drawn {
                    let color: Hsla = if active == Some(bar.axis) {
                        t.muted
                    } else {
                        t.line_strong
                    };
                    window.paint_quad(
                        fill(bar.thumb, color.opacity(alpha)).corner_radii(THICKNESS / 2.0),
                    );
                }
            }
            schedule_fade(&state, alpha, now, window, cx);
            listen(&state, &handle, &hitbox, window);
        },
    )
    .absolute()
    .inset_0()
}

/// Keeps the bars on their way out: a frame at a time while they fade, else
/// a wake-up when they start to. Nothing while they are held or gone.
fn schedule_fade(
    state: &Rc<RefCell<State>>,
    alpha: f32,
    now: Instant,
    window: &mut Window,
    cx: &mut App,
) {
    let mut guard = state.borrow_mut();
    let Some(wait) = guard.until_fade(now) else {
        return;
    };
    if alpha <= 0.0 {
        return;
    }
    if wait.is_zero() {
        window.request_animation_frame();
        return;
    }
    if guard.hide.is_some() {
        return;
    }
    let weak = Rc::downgrade(state);
    guard.hide = Some(window.spawn(cx, async move |cx| {
        loop {
            let now = cx.background_executor().now();
            let wait = match weak.upgrade() {
                Some(state) => state.borrow().until_fade(now),
                None => return,
            };
            match wait {
                Some(wait) if !wait.is_zero() => cx.background_executor().timer(wait).await,
                _ => break,
            }
        }
        if let Some(state) = weak.upgrade() {
            state.borrow_mut().hide = None;
        }
        cx.update(|window, _| window.refresh()).ok();
    }));
}

/// The bars under the pointer and the scroll of the view now: events come
/// between frames, after the last one laid the view out.
fn bars_now(handle: &ScrollHandle, hitbox: &Hitbox) -> Vec<Bar> {
    bars(
        hitbox.bounds,
        handle.bounds(),
        handle.offset(),
        handle.max_offset(),
    )
}

fn listen(state: &Rc<RefCell<State>>, handle: &ScrollHandle, hitbox: &Hitbox, window: &mut Window) {
    let (state_down, handle_down, hitbox_down) = (state.clone(), handle.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture
            || event.button != MouseButton::Left
            || !hitbox_down.is_hovered(window)
        {
            return;
        }
        let Some(bar) = bars_now(&handle_down, &hitbox_down)
            .into_iter()
            .find(|bar| bar.track.contains(&event.position))
        else {
            return;
        };
        let at = bar.along(event.position);
        let grab = if bar.thumb.contains(&event.position) {
            at - bar.thumb_start()
        } else {
            // Off the thumb: the thumb jumps there, centred on the pointer.
            let grab = bar.thumb_len() / 2.0;
            let offset = handle_down.offset();
            handle_down.set_offset(with_axis(offset, bar.axis, bar.offset_for(at - grab)));
            grab
        };
        let now = cx.background_executor().now();
        let mut state = state_down.borrow_mut();
        state.drag = Some(Drag {
            axis: bar.axis,
            grab,
        });
        state.show(now);
        cx.stop_propagation();
        window.refresh();
    });

    let (state_move, handle_move, hitbox_move) = (state.clone(), handle.clone(), hitbox.clone());
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let now = cx.background_executor().now();
        let mut state = state_move.borrow_mut();
        if let Some(drag) = state.drag {
            if event.pressed_button != Some(MouseButton::Left) {
                // The button went up where no event reached us.
                state.drag = None;
                window.refresh();
                return;
            }
            let bars = bars_now(&handle_move, &hitbox_move);
            if let Some(bar) = bars.iter().find(|bar| bar.axis == drag.axis) {
                let start = bar.along(event.position) - drag.grab;
                let offset = handle_move.offset();
                handle_move.set_offset(with_axis(offset, bar.axis, bar.offset_for(start)));
                window.refresh();
            }
            cx.stop_propagation();
            return;
        }
        let over = hitbox_move.is_hovered(window);
        let hovered = over
            .then(|| {
                bars_now(&handle_move, &hitbox_move)
                    .into_iter()
                    .find(|bar| bar.track.contains(&event.position))
                    .map(|bar| bar.axis)
            })
            .flatten();
        let mut redraw = hovered != state.hovered;
        state.hovered = hovered;
        if over && !bars_now(&handle_move, &hitbox_move).is_empty() {
            redraw |= state.show(now);
        }
        if redraw {
            window.refresh();
        }
    });

    let state_up = state.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
        if phase != DispatchPhase::Capture || event.button != MouseButton::Left {
            return;
        }
        let mut state = state_up.borrow_mut();
        // A hold of the view, such as a selection drag, may end with this
        // press too: the next frame starts the bars' countdown.
        if state.drag.take().is_some() || state.held {
            window.refresh();
        }
    });

    // The pointer left the window, maybe right off a bar: no move follows.
    let state_exit = state.clone();
    window.on_mouse_event(move |_: &MouseExitEvent, phase, window, _| {
        if phase == DispatchPhase::Capture && state_exit.borrow_mut().hovered.take().is_some() {
            window.refresh();
        }
    });

    // Not `is_hovered`: after a key press it is false until the pointer
    // moves, but the wheel still scrolls the view.
    let (state_wheel, handle_wheel, hitbox_wheel) = (state.clone(), handle.clone(), hitbox.clone());
    window.on_mouse_event(move |_: &ScrollEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture
            || !hitbox_wheel.should_handle_scroll(window)
            || bars_now(&handle_wheel, &hitbox_wheel).is_empty()
        {
            return;
        }
        let now = cx.background_executor().now();
        if state_wheel.borrow_mut().show(now) {
            window.refresh();
        }
    });
}

#[cfg(test)]
impl Scrollbars {
    fn opacity_at(&self, now: Instant) -> f32 {
        self.0.borrow().opacity_at(now)
    }

    fn is_dragged(&self) -> bool {
        self.0.borrow().drag.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::test_support::{BOX_H, BOX_W, ScrolledLines, digits};
    use gpui::{
        Entity, Modifiers, ScrollDelta, ScrollSource, TestAppContext, TouchPhase,
        VisualTestContext, size,
    };

    /// The bar along `axis` of the view as it is on screen now.
    fn bar(view: &Entity<ScrolledLines>, cx: &mut VisualTestContext, axis: Axis) -> Bar {
        view.read_with(cx, |view, _| {
            let parent = Bounds::new(point(px(0.0), px(0.0)), size(px(BOX_W), px(BOX_H)));
            bars(parent, view.view_bounds(), view.offset(), view.max_offset())
                .into_iter()
                .find(|bar| bar.axis == axis)
                .expect("a bar on this axis")
        })
    }

    fn offset(view: &Entity<ScrolledLines>, cx: &mut VisualTestContext) -> Point<Pixels> {
        view.read_with(cx, |view, _| view.offset())
    }

    fn wheel(cx: &mut VisualTestContext, at: Point<Pixels>, delta: Point<Pixels>, shift: bool) {
        cx.simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(delta),
            modifiers: if shift {
                Modifiers::shift()
            } else {
                Modifiers::none()
            },
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
    }

    #[gpui::test]
    fn dragging_the_thumb_scrolls_the_view(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let none = Modifiers::none();
        let bar = bar(&view, cx, Axis::Vertical);
        let grab = bar.thumb.center();

        cx.simulate_mouse_down(grab, MouseButton::Left, none);
        cx.simulate_mouse_move(grab + point(px(0.0), px(50.0)), MouseButton::Left, none);
        assert_eq!(offset(&view, cx), point(px(0.0), bar.offset_for(px(50.0))));
        assert!(offset(&view, cx).y < px(0.0));

        // Far past the end of the track: the end of the view.
        cx.simulate_mouse_move(grab + point(px(40.0), px(900.0)), MouseButton::Left, none);
        let max = view.read_with(cx, |view, _| view.max_offset());
        assert_eq!(offset(&view, cx), point(px(0.0), -max.y));

        cx.simulate_mouse_up(grab, MouseButton::Left, none);
        let bars = view.read_with(cx, |view, _| view.bars.clone());
        assert!(!bars.is_dragged());
    }

    #[gpui::test]
    fn a_press_on_the_track_moves_the_thumb_there_and_drags_it(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(5, 300));
        let none = Modifiers::none();
        let bar = bar(&view, cx, Axis::Horizontal);
        let end = point(bar.track.right() - px(1.0), bar.track.center().y);

        cx.simulate_mouse_down(end, MouseButton::Left, none);
        let max = view.read_with(cx, |view, _| view.max_offset());
        assert_eq!(offset(&view, cx), point(-max.x, px(0.0)));

        cx.simulate_mouse_move(bar.track.center(), MouseButton::Left, none);
        let centred = bar.offset_for((bar.track_len() - bar.thumb_len()) / 2.0);
        assert_eq!(offset(&view, cx), point(centred, px(0.0)));
        cx.simulate_mouse_up(bar.track.center(), MouseButton::Left, none);
    }

    #[gpui::test]
    fn a_press_on_a_bar_keeps_the_selection(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let area = view.read_with(cx, |view, _| view.area.clone());
        area.update(cx, |area, cx| area.select_all(cx));
        assert!(area.read_with(cx, |area, _| area.has_selection()));
        let track = bar(&view, cx, Axis::Vertical).track.center();

        cx.simulate_mouse_down(track, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(track, MouseButton::Left, Modifiers::none());

        assert!(area.read_with(cx, |area, _| area.has_selection()));
        assert!(offset(&view, cx).y < px(0.0));
    }

    #[gpui::test]
    fn a_wheel_over_the_view_scrolls_it_and_shows_the_bars(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(100, 300));
        let bars = view.read_with(cx, |view, _| view.bars.clone());
        let inside = view.read_with(cx, |view, _| view.view_bounds().center());

        wheel(cx, inside, point(px(0.0), px(-30.0)), false);
        assert_eq!(offset(&view, cx), point(px(0.0), px(-30.0)));
        assert_eq!(bars.opacity_at(cx.executor().now()), 1.0);

        // Shift is the platform's: GPUI makes it a sideways delta everywhere.
        wheel(cx, inside, point(px(-30.0), px(0.0)), true);
        assert_eq!(offset(&view, cx), point(px(-30.0), px(-30.0)));
    }

    #[gpui::test]
    fn a_view_that_does_not_scroll_shows_no_bars_and_starts_no_timer(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(3, 5));
        let bars = view.read_with(cx, |view, _| view.bars.clone());
        let inside = view.read_with(cx, |view, _| view.view_bounds().center());

        cx.simulate_mouse_move(inside, None, Modifiers::none());
        wheel(cx, inside, point(px(0.0), px(-30.0)), false);

        assert_eq!(bars.opacity_at(cx.executor().now()), 0.0);
        assert!(bars.0.borrow().hide.is_none());
    }

    #[gpui::test]
    fn the_bars_show_on_a_move_over_the_view_and_fade_a_second_later(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let bars = view.read_with(cx, |view, _| view.bars.clone());
        let now = |cx: &mut VisualTestContext| cx.executor().now();
        let inside = view.read_with(cx, |view, _| view.view_bounds().center());
        assert_eq!(bars.opacity_at(now(cx)), 0.0);

        cx.simulate_mouse_move(inside, None, Modifiers::none());
        assert_eq!(bars.opacity_at(now(cx)), 1.0);

        cx.executor().advance_clock(SHOW_FOR + FADE);
        cx.run_until_parked();
        assert_eq!(bars.opacity_at(now(cx)), 0.0);
        assert!(bars.0.borrow().hide.is_none());
    }

    #[gpui::test]
    fn a_hovered_bar_stays_until_the_pointer_leaves_it(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let bars = view.read_with(cx, |view, _| view.bars.clone());
        let now = |cx: &mut VisualTestContext| cx.executor().now();
        let track = bar(&view, cx, Axis::Vertical).track.center();
        let inside = view.read_with(cx, |view, _| view.view_bounds().center());

        cx.simulate_mouse_move(track, None, Modifiers::none());
        cx.executor().advance_clock(SHOW_FOR * 5);
        cx.run_until_parked();
        assert_eq!(bars.opacity_at(now(cx)), 1.0);

        cx.simulate_mouse_move(inside, None, Modifiers::none());
        assert_eq!(bars.opacity_at(now(cx)), 1.0);
        cx.executor().advance_clock(SHOW_FOR + FADE);
        cx.run_until_parked();
        assert_eq!(bars.opacity_at(now(cx)), 0.0);
    }

    #[gpui::test]
    fn a_bar_left_out_of_the_window_lets_go(cx: &mut TestAppContext) {
        let (view, cx) = ScrolledLines::open(cx, digits(100, 5));
        let bars = view.read_with(cx, |view, _| view.bars.clone());
        let now = |cx: &mut VisualTestContext| cx.executor().now();
        let track = bar(&view, cx, Axis::Vertical).track.center();

        cx.simulate_mouse_move(track, None, Modifiers::none());
        cx.simulate_event(MouseExitEvent {
            position: track,
            pressed_button: None,
            modifiers: Modifiers::none(),
        });
        cx.executor().advance_clock(SHOW_FOR + FADE);
        cx.run_until_parked();
        assert_eq!(bars.opacity_at(now(cx)), 0.0);
    }

    #[test]
    fn a_view_that_does_not_scroll_has_no_thumb() {
        assert_eq!(thumb(px(100.0), px(100.0), px(0.0), px(0.0)), None);
        assert_eq!(thumb(px(100.0), px(100.0), px(-5.0), px(0.0)), None);
        assert_eq!(thumb(px(0.0), px(100.0), px(50.0), px(0.0)), None);
    }

    #[test]
    fn the_thumb_is_the_share_of_the_view_and_moves_with_the_offset() {
        // A view of 100 over content of 400: a quarter of the track.
        assert_eq!(
            thumb(px(200.0), px(100.0), px(300.0), px(0.0)),
            Some((px(0.0), px(50.0)))
        );
        assert_eq!(
            thumb(px(200.0), px(100.0), px(300.0), px(-150.0)),
            Some((px(75.0), px(50.0)))
        );
        assert_eq!(
            thumb(px(200.0), px(100.0), px(300.0), px(-300.0)),
            Some((px(150.0), px(50.0)))
        );
        // Out of range offsets stay on the track.
        assert_eq!(
            thumb(px(200.0), px(100.0), px(300.0), px(-900.0)),
            Some((px(150.0), px(50.0)))
        );
    }

    #[test]
    fn a_long_view_keeps_a_thumb_that_can_be_grabbed() {
        assert_eq!(
            thumb(px(200.0), px(100.0), px(100_000.0), px(0.0)),
            Some((px(0.0), MIN_THUMB))
        );
        // But never longer than its track.
        assert_eq!(
            thumb(px(10.0), px(100.0), px(100_000.0), px(0.0)),
            Some((px(0.0), px(10.0)))
        );
    }

    #[test]
    fn the_offset_follows_the_thumb_and_stays_in_range() {
        assert_eq!(offset_at(px(200.0), px(50.0), px(300.0), px(0.0)), px(0.0));
        assert_eq!(
            offset_at(px(200.0), px(50.0), px(300.0), px(75.0)),
            px(-150.0)
        );
        assert_eq!(
            offset_at(px(200.0), px(50.0), px(300.0), px(150.0)),
            px(-300.0)
        );
        assert_eq!(
            offset_at(px(200.0), px(50.0), px(300.0), px(-20.0)),
            px(0.0)
        );
        assert_eq!(
            offset_at(px(200.0), px(50.0), px(300.0), px(999.0)),
            px(-300.0)
        );
        // A thumb as long as its track cannot move.
        assert_eq!(offset_at(px(50.0), px(50.0), px(300.0), px(10.0)), px(0.0));
    }

    #[test]
    fn the_bars_sit_in_the_padding_right_of_and_below_the_view() {
        let parent = Bounds::new(point(px(0.0), px(0.0)), size(px(500.0), px(320.0)));
        let view = Bounds::new(point(px(16.0), px(10.0)), size(px(456.0), px(300.0)));
        let drawn = bars(
            parent,
            view,
            point(px(0.0), px(0.0)),
            point(px(456.0), px(300.0)),
        );
        assert_eq!(drawn.len(), 2);

        let vertical = drawn[0];
        assert_eq!(vertical.axis, Axis::Vertical);
        assert_eq!(
            vertical.track,
            Bounds::new(point(px(472.0), px(10.0)), size(px(28.0), px(300.0)))
        );
        // Centred across the padding; half the track for half the content.
        assert_eq!(
            vertical.thumb,
            Bounds::new(point(px(483.0), px(10.0)), size(THICKNESS, px(150.0)))
        );

        let horizontal = drawn[1];
        assert_eq!(horizontal.axis, Axis::Horizontal);
        assert_eq!(
            horizontal.track,
            Bounds::new(point(px(16.0), px(310.0)), size(px(456.0), px(10.0)))
        );
        assert_eq!(
            horizontal.thumb,
            Bounds::new(point(px(16.0), px(312.0)), size(px(228.0), THICKNESS))
        );
    }

    #[test]
    fn an_axis_without_scroll_or_padding_has_no_bar() {
        let parent = Bounds::new(point(px(0.0), px(0.0)), size(px(500.0), px(310.0)));
        let view = Bounds::new(point(px(16.0), px(10.0)), size(px(456.0), px(300.0)));
        // No horizontal scroll, and no padding below for it anyway.
        let drawn = bars(
            parent,
            view,
            point(px(0.0), px(0.0)),
            point(px(0.0), px(50.0)),
        );
        assert_eq!(
            drawn.iter().map(|bar| bar.axis).collect::<Vec<_>>(),
            [Axis::Vertical]
        );
        let drawn = bars(
            parent,
            view,
            point(px(0.0), px(0.0)),
            point(px(80.0), px(0.0)),
        );
        assert!(drawn.is_empty());
    }

    #[test]
    fn the_bars_show_for_a_second_then_fade() {
        assert_eq!(opacity(None, FADE), 0.0);
        assert_eq!(opacity(Some(Duration::ZERO), FADE), 1.0);
        assert_eq!(opacity(Some(SHOW_FOR), FADE), 1.0);
        assert_eq!(opacity(Some(SHOW_FOR + FADE / 2), FADE), 0.5);
        assert_eq!(opacity(Some(SHOW_FOR + FADE), FADE), 0.0);
        assert_eq!(opacity(Some(SHOW_FOR * 10), FADE), 0.0);
    }

    #[test]
    fn with_reduced_motion_the_bars_go_at_once() {
        assert_eq!(
            opacity(Some(SHOW_FOR - Duration::from_millis(1)), Duration::ZERO),
            1.0
        );
        assert_eq!(opacity(Some(SHOW_FOR), Duration::ZERO), 0.0);
    }

    #[test]
    fn a_hold_keeps_the_bars_and_its_end_starts_the_countdown() {
        let start = Instant::now();
        let mut state = State::default();
        assert_eq!(state.paint_opacity(false, start), 0.0);
        assert_eq!(state.until_fade(start), None);

        assert_eq!(state.paint_opacity(true, start), 1.0);
        let later = start + SHOW_FOR * 5;
        assert_eq!(state.paint_opacity(true, later), 1.0);
        assert_eq!(state.until_fade(later), None);

        // Released long after the hold began: still a full second to go.
        assert_eq!(state.paint_opacity(false, later), 1.0);
        assert_eq!(state.until_fade(later), Some(SHOW_FOR));
        assert_eq!(state.paint_opacity(false, later + SHOW_FOR + FADE), 0.0);
    }

    #[test]
    fn an_activity_redraws_only_bars_not_fully_shown() {
        let start = Instant::now();
        let mut state = State::default();
        assert!(state.show(start));
        assert!(!state.show(start + SHOW_FOR / 2));
        // Fading: drawn again at full.
        assert!(state.show(start + SHOW_FOR / 2 + SHOW_FOR + FADE / 2));
    }
}
