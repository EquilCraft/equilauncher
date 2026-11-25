//! The memory slider (F1, F2): the scale as pure functions, and the control.

use std::cell::Cell;
use std::rc::Rc;

use equil_core::settings::{RAM_STEP_MIB, RamBounds};
use gpui::{
    AnyElement, App, BoxShadow, CursorStyle, DispatchPhase, FocusHandle, HitboxBehavior,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Styled, Window, canvas, div, point, px,
};

use crate::i18n::Lang;
use crate::theme::{TypeStyle, size, theme};

/// The slider's width: the 480 px modal less 2 x 20 px padding and 2 x 8 px
/// margin.
pub const SLIDER_W: f32 = 424.0;
const MIB_PER_GB: u32 = 1024;
/// Up to this many whole GB every one is numbered.
const NUMBER_ALL_UP_TO: usize = 12;

/// A tick of the scale: every 512 MiB step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mark {
    pub mib: u32,
    /// The number under the tick, in GB; only whole GB carry one, and above
    /// 12 of them only 1 and the even ones.
    pub label: Option<u32>,
}

impl Mark {
    /// A half GB gets a shorter tick.
    pub fn is_whole(&self) -> bool {
        self.mib.is_multiple_of(MIB_PER_GB)
    }
}

/// The ticks of the scale from the minimum to the maximum.
pub fn slider_marks(bounds: &RamBounds) -> Vec<Mark> {
    let mibs: Vec<u32> = (bounds.min_mib..=bounds.max_mib)
        .step_by(RAM_STEP_MIB as usize)
        .collect();
    let whole = mibs.iter().filter(|m| m.is_multiple_of(MIB_PER_GB)).count();
    mibs.into_iter()
        .map(|mib| {
            let gb = mib / MIB_PER_GB;
            let numbered = mib.is_multiple_of(MIB_PER_GB)
                && (whole <= NUMBER_ALL_UP_TO || gb == 1 || gb.is_multiple_of(2));
            Mark {
                mib,
                label: numbered.then_some(gb),
            }
        })
        .collect()
}

/// Where `mib` sits on the scale, from 0 to 1.
pub fn fraction(mib: u32, bounds: &RamBounds) -> f32 {
    if bounds.is_fixed() {
        return 0.0;
    }
    let span = (bounds.max_mib - bounds.min_mib) as f32;
    (mib.clamp(bounds.min_mib, bounds.max_mib) - bounds.min_mib) as f32 / span
}

/// The value under the pointer `x` px from the track's left edge, on the 512
/// MiB step.
pub fn value_at(x: f32, width: f32, bounds: &RamBounds) -> u32 {
    if bounds.is_fixed() || width <= 0.0 || x.is_nan() {
        return bounds.min_mib;
    }
    let steps = (bounds.max_mib - bounds.min_mib) / RAM_STEP_MIB;
    let at = (x / width).clamp(0.0, 1.0) * steps as f32;
    // `at` lies in 0..=steps, so the cast keeps its value.
    bounds.min_mib + at.round() as u32 * RAM_STEP_MIB
}

/// The value a key asks for, if it is one of the slider's.
pub fn key_value(key: &str, current: u32, bounds: &RamBounds) -> Option<u32> {
    let current = bounds.clamp(current);
    match key {
        "left" | "down" => Some(current.saturating_sub(RAM_STEP_MIB).max(bounds.min_mib)),
        "right" | "up" => Some((current + RAM_STEP_MIB).min(bounds.max_mib)),
        "home" => Some(bounds.min_mib),
        "end" => Some(bounds.max_mib),
        _ => None,
    }
}

/// Which way the value tag hangs from the thumb.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagAnchor {
    /// Starts at the thumb: the thumb is at the left end.
    Start,
    Center,
    /// Ends at the thumb: the thumb is at the right end.
    End,
}

/// The tag stays inside the scale: at either end it sits over the thumb.
pub fn tag_anchor(mib: u32, bounds: &RamBounds) -> TagAnchor {
    if mib <= bounds.min_mib {
        TagAnchor::Start
    } else if mib >= bounds.max_mib {
        TagAnchor::End
    } else {
        TagAnchor::Center
    }
}

/// "4 GB" or "4,5 ГБ": the value in GB with a half where there is one.
pub fn gb_number(mib: u32, lang: Lang) -> String {
    let whole = mib / MIB_PER_GB;
    if mib.is_multiple_of(MIB_PER_GB) {
        return whole.to_string();
    }
    let sep = match lang {
        Lang::En => '.',
        Lang::Ru => ',',
    };
    // The step is 512 MiB, so the rest is a half.
    format!("{whole}{sep}5")
}

/// Called with the MiB value the player asks for.
pub type ChangeHandler = Rc<dyn Fn(u32, &mut Window, &mut App)>;

/// What the slider shows and does.
pub struct SliderSpec {
    pub bounds: RamBounds,
    pub value: u32,
    /// The text of the value tag, such as "4,5 ГБ".
    pub tag: String,
    /// Fixed bounds: drawn dimmed and deaf.
    pub disabled: bool,
    pub focus: FocusHandle,
    pub dragging: Rc<Cell<bool>>,
    pub on_change: ChangeHandler,
}

/// The slider as an element of [`SLIDER_W`] px.
pub fn slider(spec: SliderSpec, cx: &App) -> AnyElement {
    let t = *theme(cx);
    let SliderSpec {
        bounds,
        value,
        tag,
        disabled,
        focus,
        dragging,
        on_change,
    } = spec;
    let x_of = |mib: u32| fraction(mib, &bounds) * SLIDER_W;
    let thumb_x = x_of(value);
    let accent = if disabled {
        t.muted.alpha(0.55)
    } else {
        t.gold
    };

    let ticks = slider_marks(&bounds).into_iter().map(|mark| {
        let lit = mark.mib <= value && !disabled;
        let (top, height) = if mark.is_whole() {
            (3.0, 10.0)
        } else {
            (5.0, 6.0)
        };
        let colour = if lit {
            t.gold.alpha(0.65)
        } else {
            t.line_strong
        };
        let tick = div()
            .absolute()
            .left(px(x_of(mark.mib) - 1.0))
            .top(px(top))
            .w(px(2.0))
            .h(px(height))
            .rounded(px(1.0))
            .bg(colour);
        let label = mark.label.map(|gb| {
            let current = mark.mib == value && !disabled;
            let mut label = div()
                .absolute()
                .left(px(x_of(mark.mib) - 20.0))
                .top(px(18.0))
                .w(px(40.0))
                .flex()
                .justify_center()
                .text_small()
                .tnum()
                .text_color(if current { t.gold_text } else { t.muted })
                .child(gb.to_string());
            if current {
                label = label.font_weight(gpui::FontWeight::SEMIBOLD);
            }
            label
        });
        div().child(tick).children(label)
    });

    let thumb = div()
        .absolute()
        .left(px(thumb_x - 8.0))
        .top_0()
        .size(px(16.0))
        .rounded_full()
        .bg(accent)
        .border(px(3.0))
        .border_color(t.surface_2)
        .shadow(if disabled {
            Vec::new()
        } else {
            vec![BoxShadow {
                color: t.gold,
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(1.0),
                inset: false,
            }]
        });

    let (tag_fg, tag_line, tag_fill) = if disabled {
        (t.muted, t.line_strong, t.raised)
    } else {
        (t.gold_text, t.gold_tint_35, t.gold_tint_7)
    };
    let tag_box = div()
        .flex_none()
        .px(px(6.0))
        .py(px(1.0))
        .rounded(px(5.0))
        .border_1()
        .border_color(tag_line)
        .bg(tag_fill)
        .text_secondary()
        .tnum()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(tag_fg)
        .whitespace_nowrap()
        .child(tag);
    let tag_holder = match tag_anchor(value, &bounds) {
        TagAnchor::Start => div().absolute().left(px(thumb_x - 8.0)),
        TagAnchor::End => div().absolute().right(px(SLIDER_W - thumb_x - 8.0)),
        // A zero-width box centres a tag of any width over the thumb.
        TagAnchor::Center => div()
            .absolute()
            .left(px(thumb_x))
            .w_0()
            .flex()
            .justify_center(),
    }
    .top(px(-26.0))
    .child(tag_box);

    let mut root = div()
        .id("settings-ram-slider")
        .relative()
        .flex_none()
        .w(px(SLIDER_W))
        .h(px(34.0))
        .mt(px(32.0))
        .mb(px(2.0))
        .mx(size::GRID)
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(6.0))
                .h(px(4.0))
                .rounded(px(2.0))
                .bg(t.line),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(6.0))
                .h(px(4.0))
                .w(px(thumb_x))
                .rounded(px(2.0))
                .bg(accent),
        )
        .children(ticks)
        .child(thumb)
        .child(tag_holder);
    if disabled {
        return root.into_any_element();
    }

    let on_key = {
        let on_change = Rc::clone(&on_change);
        move |event: &KeyDownEvent, window: &mut Window, cx: &mut App| {
            if let Some(next) = key_value(event.keystroke.key.as_str(), value, &bounds) {
                on_change(next, window, cx);
                cx.stop_propagation();
            }
        }
    };
    root = root
        .cursor(CursorStyle::PointingHand)
        .track_focus(&focus)
        .on_key_down(on_key)
        .child(
            canvas(
                |track, window, _| window.insert_hitbox(track, HitboxBehavior::Normal),
                move |track, hitbox, window, _| {
                    let change = {
                        let on_change = Rc::clone(&on_change);
                        move |x: Pixels, window: &mut Window, cx: &mut App| {
                            let next = value_at(
                                f32::from(x - track.origin.x),
                                f32::from(track.size.width),
                                &bounds,
                            );
                            on_change(next, window, cx);
                        }
                    };
                    let (down_drag, down_focus, down_change) =
                        (Rc::clone(&dragging), focus.clone(), change.clone());
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Bubble
                            && event.button == MouseButton::Left
                            && hitbox.is_hovered(window)
                        {
                            down_drag.set(true);
                            window.focus(&down_focus, cx);
                            down_change(event.position.x, window, cx);
                        }
                    });
                    let move_drag = Rc::clone(&dragging);
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble || !move_drag.get() {
                            return;
                        }
                        if event.pressed_button == Some(MouseButton::Left) {
                            change(event.position.x, window, cx);
                        } else {
                            move_drag.set(false);
                        }
                    });
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                        if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                            dragging.set(false);
                        }
                    });
                },
            )
            .absolute()
            .size_full(),
        );
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(max_mib: u32) -> RamBounds {
        RamBounds {
            min_mib: 1024,
            max_mib,
        }
    }

    fn labels(bounds: &RamBounds) -> Vec<u32> {
        slider_marks(bounds)
            .iter()
            .filter_map(|mark| mark.label)
            .collect()
    }

    #[test]
    fn a_scale_ending_on_a_half_gb_ends_with_an_unnumbered_tick() {
        let marks = slider_marks(&bounds(4608));
        assert_eq!(marks.len(), 8);
        assert_eq!(marks.first().map(|m| m.mib), Some(1024));
        let last = marks.last().copied();
        assert_eq!(
            last,
            Some(Mark {
                mib: 4608,
                label: None
            })
        );
        assert_eq!(labels(&bounds(4608)), [1, 2, 3, 4]);
        // Each half GB is a short tick without a number.
        let halves: Vec<u32> = marks
            .iter()
            .filter(|m| !m.is_whole())
            .map(|m| m.mib)
            .collect();
        assert_eq!(halves, [1536, 2560, 3584, 4608]);
    }

    #[test]
    fn twelve_gb_numbers_every_gb() {
        assert_eq!(labels(&bounds(12 * 1024)), (1..=12).collect::<Vec<_>>());
    }

    #[test]
    fn thirteen_gb_numbers_one_and_the_even_ones() {
        assert_eq!(labels(&bounds(13 * 1024)), [1, 2, 4, 6, 8, 10, 12]);
    }

    #[test]
    fn sixteen_gb_numbers_one_and_the_even_ones() {
        assert_eq!(labels(&bounds(16 * 1024)), [1, 2, 4, 6, 8, 10, 12, 14, 16]);
        assert_eq!(slider_marks(&bounds(16 * 1024)).len(), 31);
    }

    #[test]
    fn fixed_bounds_have_the_one_tick_of_1_gb() {
        let fixed = bounds(1024);
        assert_eq!(
            slider_marks(&fixed),
            [Mark {
                mib: 1024,
                label: Some(1)
            }]
        );
        assert_eq!(fraction(1024, &fixed), 0.0);
        assert_eq!(value_at(100.0, 424.0, &fixed), 1024);
    }

    #[test]
    fn the_pointer_picks_the_ends() {
        let b = bounds(12 * 1024);
        assert_eq!(value_at(0.0, 400.0, &b), 1024);
        assert_eq!(value_at(-30.0, 400.0, &b), 1024);
        assert_eq!(value_at(400.0, 400.0, &b), 12 * 1024);
        assert_eq!(value_at(900.0, 400.0, &b), 12 * 1024);
    }

    #[test]
    fn the_pointer_picks_the_middle_and_snaps_to_512_mib() {
        // 1..=5 GB over 400 px: 100 px per GB, 50 px per step.
        let b = bounds(5 * 1024);
        assert_eq!(value_at(200.0, 400.0, &b), 3 * 1024);
        assert_eq!(value_at(120.0, 400.0, &b), 2048);
        assert_eq!(value_at(124.0, 400.0, &b), 2048);
        assert_eq!(value_at(126.0, 400.0, &b), 2048 + 512);
        assert_eq!(value_at(76.0, 400.0, &b), 2048);
        assert_eq!(value_at(74.0, 400.0, &b), 1024 + 512);
        assert_eq!(value_at(24.0, 400.0, &b), 1024);
        assert_eq!(value_at(26.0, 400.0, &b), 1536);
        for x in 0..=400 {
            let v = value_at(x as f32, 400.0, &b);
            assert_eq!((v - b.min_mib) % RAM_STEP_MIB, 0, "x = {x}");
            assert!((b.min_mib..=b.max_mib).contains(&v));
        }
    }

    #[test]
    fn a_scale_ending_on_a_half_gb_is_reachable() {
        let b = bounds(4608);
        assert_eq!(value_at(1000.0, 400.0, &b), 4608);
    }

    #[test]
    fn keys_move_one_step_and_stay_inside() {
        let b = bounds(3 * 1024);
        assert_eq!(key_value("right", 1024, &b), Some(1536));
        assert_eq!(key_value("left", 1536, &b), Some(1024));
        assert_eq!(key_value("left", 1024, &b), Some(1024));
        assert_eq!(key_value("right", 3 * 1024, &b), Some(3 * 1024));
        assert_eq!(key_value("home", 2048, &b), Some(1024));
        assert_eq!(key_value("end", 2048, &b), Some(3 * 1024));
        assert_eq!(key_value("a", 2048, &b), None);
    }

    #[test]
    fn the_tag_stays_inside_at_the_ends() {
        let b = bounds(4 * 1024);
        assert_eq!(tag_anchor(1024, &b), TagAnchor::Start);
        assert_eq!(tag_anchor(2048, &b), TagAnchor::Center);
        assert_eq!(tag_anchor(4096, &b), TagAnchor::End);
        // Nothing to choose: the tag sits over the only thumb, at the start.
        assert_eq!(tag_anchor(1024, &bounds(1024)), TagAnchor::Start);
    }

    #[test]
    fn the_value_reads_with_a_half_in_both_languages() {
        assert_eq!(gb_number(4096, Lang::Ru), "4");
        assert_eq!(gb_number(4608, Lang::Ru), "4,5");
        assert_eq!(gb_number(4608, Lang::En), "4.5");
        assert_eq!(gb_number(1024, Lang::En), "1");
    }
}
