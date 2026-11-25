//! The title bar and the window buttons of each system.

use gpui::{
    AnyElement, App, Div, ElementId, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, Window, WindowControlArea, div,
    prelude::*, px, rgb,
};

use super::{CloseHandler, PlatformStyle, left_inset, platform_style};
use crate::icon::{IconName, icon, icon_hover};
use crate::theme::{Theme, size as dims, theme};

/// The right padding of a bar with the Linux or macOS controls: it lines up
/// with the content's right edge (x = 932).
const BAR_PAD_RIGHT: gpui::Pixels = px(28.0);
/// The gap between the right slot and the window buttons.
const CONTROLS_GAP: gpui::Pixels = px(10.0);
/// The gap between the GNOME-style round buttons.
const LINUX_GAP: gpui::Pixels = px(8.0);
/// The round Linux button's fill (the mockups' `#1d1b18`).
const LINUX_BUTTON_FILL: u32 = 0x001d_1b18;
/// The Windows close button's hover (the system's red).
const WIN_CLOSE_HOVER: u32 = 0x00e8_1123;
const WIN_GLYPH: gpui::Pixels = px(10.0);
const LINUX_GLYPH: gpui::Pixels = px(8.0);

/// A window button. There is no maximise: the window has one fixed size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Close,
}

/// The buttons the launcher draws on `style`, left to right. macOS has none:
/// its traffic lights are the system's.
pub const fn window_buttons(style: PlatformStyle) -> &'static [WindowButton] {
    match style {
        PlatformStyle::Windows | PlatformStyle::Linux => {
            &[WindowButton::Minimize, WindowButton::Close]
        }
        PlatformStyle::Mac => &[],
    }
}

/// The 40 px title bar: `left` (the brand) takes the free width and drags the
/// window, `right` follows it, and the window buttons end the bar.
///
/// On Windows the system takes the mouse over every part of the bar that is a
/// drag area, so an interactive widget in a slot must call `.occlude()`.
pub fn title_bar(
    left: AnyElement,
    right: AnyElement,
    on_close: CloseHandler,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let style = platform_style();
    let t = *theme(cx);
    let controls = window_controls(on_close, window, cx);
    let bar = div()
        .id("equil-title-bar")
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .w_full()
        .h(dims::TITLE_BAR_H)
        .pl(left_inset())
        .when(style != PlatformStyle::Windows, |el| el.pr(BAR_PAD_RIGHT))
        .border_b_1()
        .border_color(t.line)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .items_center()
                .min_w_0()
                .child(left),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(right),
        )
        .when(style != PlatformStyle::Mac, |el| {
            el.child(div().ml(CONTROLS_GAP - px(6.0)).child(controls))
        });
    drag_area(bar, "equil-title-bar-drag", window, cx).into_any_element()
}

/// The window buttons alone, for the logs header, which is its own title bar:
/// Windows' two flush with the corner, the round Linux ones, and nothing on
/// macOS, where the traffic lights are the system's.
pub fn window_controls(on_close: CloseHandler, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = *theme(cx);
    match platform_style() {
        PlatformStyle::Windows => windows_buttons(&t).into_any_element(),
        PlatformStyle::Linux => linux_buttons(on_close, window, &t).into_any_element(),
        PlatformStyle::Mac => div().into_any_element(),
    }
}

/// The top 40 px of the login and the splash, which have no bar: the window
/// buttons float over the background and the strip drags the window. Put it
/// last among the children of a relatively positioned window root.
pub fn floating_controls(on_close: CloseHandler, window: &mut Window, cx: &mut App) -> AnyElement {
    let style = platform_style();
    let strip = div()
        .id("equil-floating-controls")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(dims::TITLE_BAR_H)
        .flex()
        .flex_row()
        .items_center()
        .justify_end()
        .when(style != PlatformStyle::Windows, |el| el.pr(BAR_PAD_RIGHT))
        .when(style != PlatformStyle::Mac, |el| {
            el.child(window_controls(on_close, window, cx))
        });
    drag_area(strip, "equil-floating-controls-drag", window, cx).into_any_element()
}

/// Makes `el` drag the window: Windows' system does it for the drag area; on
/// Linux and macOS a press followed by a move starts the move (so a click on a
/// child button is not taken for a drag). The window cannot be maximised, so
/// there is no zoom on Linux and no window menu; on macOS the system's
/// double-click action runs (it never zooms a non-resizable window).
fn drag_area(
    el: Stateful<Div>,
    key: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let style = platform_style();
    let el = el.window_control_area(WindowControlArea::Drag);
    if style == PlatformStyle::Windows {
        // The system moves the window.
        return el;
    }

    let pressed = window.use_keyed_state(ElementId::from(key), cx, |_, _| false);
    let set = |pressed: &gpui::Entity<bool>, value: bool, cx: &mut App| {
        if *pressed.read(cx) != value {
            pressed.update(cx, |state, _| *state = value);
        }
    };

    el.on_mouse_down(MouseButton::Left, {
        let pressed = pressed.clone();
        move |_, _, cx| set(&pressed, true, cx)
    })
    .on_mouse_up(MouseButton::Left, {
        let pressed = pressed.clone();
        move |_, _, cx| set(&pressed, false, cx)
    })
    .on_mouse_down_out({
        let pressed = pressed.clone();
        move |_, _, cx| set(&pressed, false, cx)
    })
    .on_mouse_move(move |_, window, cx| {
        if *pressed.read(cx) {
            set(&pressed, false, cx);
            window.start_window_move();
        }
    })
    .when(style == PlatformStyle::Mac, |el| {
        el.on_click(|e, window, _| {
            if e.click_count() == 2 {
                window.titlebar_double_click();
            }
        })
    })
}

/// Minimise and close: 46 × 40, flush right. The system reacts to the marked
/// areas, and a close reaches the handler installed by `install_close_handler`.
fn windows_buttons(t: &Theme) -> Div {
    let mut row = div().flex().flex_row().flex_none().h(dims::WIN_BUTTON_H);
    for button in window_buttons(PlatformStyle::Windows) {
        row = row.child(match button {
            WindowButton::Minimize => caption_button(
                "equil-win-minimize",
                IconName::WinMinimize,
                WindowControlArea::Min,
                false,
                t,
            ),
            WindowButton::Close => caption_button(
                "equil-win-close",
                IconName::WinClose,
                WindowControlArea::Close,
                true,
                t,
            ),
        });
    }
    row
}

fn caption_button(
    id: &'static str,
    glyph: IconName,
    area: WindowControlArea,
    close: bool,
    t: &Theme,
) -> Stateful<Div> {
    let (hover_bg, hover_fg): (Hsla, Hsla) = if close {
        (rgb(WIN_CLOSE_HOVER).into(), gpui::white())
    } else {
        (t.text.opacity(0.08), t.text)
    };
    div()
        .id(id)
        .group(id)
        .flex()
        .items_center()
        .justify_center()
        // The drag area behind must not take the click.
        .occlude()
        .w(dims::WIN_BUTTON_W)
        .h(dims::WIN_BUTTON_H)
        .text_color(t.muted)
        .hover(move |s| s.bg(hover_bg))
        .window_control_area(area)
        .child(icon_hover(glyph, t.muted, hover_fg, id).size(WIN_GLYPH))
}

/// GNOME-style: 20 px round buttons, 8 px apart.
fn linux_buttons(on_close: CloseHandler, window: &Window, t: &Theme) -> Div {
    let controls = window.window_controls();
    let mut row = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(LINUX_GAP);
    for button in window_buttons(PlatformStyle::Linux) {
        match button {
            WindowButton::Minimize if controls.minimize => {
                row = row.child(round_button(
                    "equil-linux-minimize",
                    IconName::WinMinimize,
                    t,
                    |window, _| window.minimize_window(),
                ));
            }
            WindowButton::Minimize => {}
            WindowButton::Close => {
                let on_close = on_close.clone();
                row = row.child(round_button(
                    "equil-linux-close",
                    IconName::WinClose,
                    t,
                    move |window, cx| on_close(window, cx),
                ));
            }
        }
    }
    row
}

fn round_button(
    id: &'static str,
    glyph: IconName,
    t: &Theme,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let hover = t.line_strong;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(dims::LINUX_BUTTON)
        .rounded_full()
        .bg(rgb(LINUX_BUTTON_FILL))
        .text_color(t.text)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        // A press on a button never starts a window move.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |e, window, cx| {
            cx.stop_propagation();
            if e.standard_click() {
                on_click(window, cx);
            }
        })
        .child(icon(glyph, t.text).size(LINUX_GLYPH))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_and_linux_have_minimise_and_close_only() {
        for style in [PlatformStyle::Windows, PlatformStyle::Linux] {
            assert_eq!(
                window_buttons(style),
                &[WindowButton::Minimize, WindowButton::Close]
            );
        }
    }

    #[test]
    fn macos_draws_no_buttons_of_its_own() {
        assert!(window_buttons(PlatformStyle::Mac).is_empty());
    }
}
