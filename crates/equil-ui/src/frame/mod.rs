//! The window frame (Q15 B): no system frame, the 40 px top bar is the title
//! bar on every system. Windows marks its buttons for the system, macOS keeps
//! the system's traffic lights, and Linux draws everything itself.

mod controls;
mod csd;

use std::rc::Rc;

use gpui::{
    App, Bounds, Pixels, SharedString, Size, TitlebarOptions, Window, WindowBackgroundAppearance,
    WindowBounds, WindowDecorations, WindowOptions, point, px, size,
};

use crate::theme::size as dims;

pub use controls::{floating_controls, title_bar, window_controls};
pub use csd::window_frame;

/// Where the system's traffic lights sit in the bar, and where the left slot
/// of the bar starts after them (the buttons end at x = 66, then 16 px).
const MAC_TRAFFIC_LIGHTS: (f32, f32) = (14.0, 14.0);
const MAC_LEFT_INSET: Pixels = px(82.0);

/// What an OS close does: it asks the app, and the window stays open.
pub type CloseHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// How a system draws and handles the window buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformStyle {
    Windows,
    Mac,
    Linux,
}

/// The style of the system the launcher was built for; FreeBSD counts as Linux.
pub const fn platform_style() -> PlatformStyle {
    if cfg!(target_os = "windows") {
        PlatformStyle::Windows
    } else if cfg!(target_os = "macos") {
        PlatformStyle::Mac
    } else {
        PlatformStyle::Linux
    }
}

/// Where the first thing in a title bar or a logs header starts: 16 px, or
/// after the traffic lights on macOS.
pub const fn left_inset() -> Pixels {
    match platform_style() {
        PlatformStyle::Mac => MAC_LEFT_INSET,
        PlatformStyle::Windows | PlatformStyle::Linux => dims::TITLE_BAR_PAD_LEFT,
    }
}

/// The window's size: the 960×600 content, and on Linux the client-side
/// shadow and outline around it.
pub fn window_size(style: PlatformStyle) -> Size<Pixels> {
    let edge = if style == PlatformStyle::Linux {
        csd::FRAME_EDGE * 2.0
    } else {
        px(0.0)
    };
    size(dims::WINDOW_W + edge, dims::WINDOW_H + edge)
}

/// The main window: one fixed size, centred, with client-side decorations and a
/// transparent title bar. It cannot be resized or maximised. Linux ignores
/// `is_resizable` (the pinned GPUI sets only the minimum there), so the
/// minimum is the size, there are no resize edges, and a window manager that
/// still gives more room gets the content at the top left.
pub fn window_options(title: SharedString, app_id: String, cx: &App) -> WindowOptions {
    let style = platform_style();
    let bounds = Bounds::centered(None, window_size(style), cx);
    options_for(bounds, title, app_id, style)
}

fn options_for(
    bounds: Bounds<Pixels>,
    title: SharedString,
    app_id: String,
    style: PlatformStyle,
) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            appears_transparent: true,
            traffic_light_position: (style == PlatformStyle::Mac)
                .then(|| point(px(MAC_TRAFFIC_LIGHTS.0), px(MAC_TRAFFIC_LIGHTS.1))),
        }),
        window_min_size: Some(window_size(style)),
        is_resizable: false,
        window_decorations: Some(WindowDecorations::Client),
        // Rounded corners and the shadow need a see-through window; Windows and
        // macOS shape their own.
        window_background: if style == PlatformStyle::Linux {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        },
        app_id: Some(app_id),
        ..WindowOptions::default()
    }
}

/// Routes an OS close (the Windows close area, the macOS button, Alt+F4) to
/// `on_close`. The window stays open; `on_close` decides what happens.
pub fn install_close_handler(window: &Window, cx: &App, on_close: CloseHandler) {
    window.on_window_should_close(cx, move |window, cx| {
        on_close(window, cx);
        false
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds() -> Bounds<Pixels> {
        Bounds::new(point(px(100.0), px(50.0)), size(px(960.0), px(600.0)))
    }

    fn options(style: PlatformStyle) -> WindowOptions {
        options_for(bounds(), "Launcher".into(), "app.id".to_owned(), style)
    }

    #[test]
    fn platform_style_follows_the_build_target() {
        let expected = if cfg!(windows) {
            PlatformStyle::Windows
        } else if cfg!(target_os = "macos") {
            PlatformStyle::Mac
        } else {
            // Linux and FreeBSD.
            PlatformStyle::Linux
        };
        assert_eq!(platform_style(), expected);
    }

    #[test]
    fn options_ask_for_our_own_frame() {
        for style in [
            PlatformStyle::Windows,
            PlatformStyle::Mac,
            PlatformStyle::Linux,
        ] {
            let o = options(style);
            assert_eq!(o.window_decorations, Some(WindowDecorations::Client));
            assert!(!o.is_resizable);
            assert_eq!(o.window_min_size, Some(window_size(style)));
            assert_eq!(o.window_bounds, Some(WindowBounds::Windowed(bounds())));
            assert_eq!(o.app_id.as_deref(), Some("app.id"));
            let bar = o.titlebar.expect("titlebar options");
            assert!(bar.appears_transparent);
            assert_eq!(bar.title.as_deref(), Some("Launcher"));
        }
    }

    #[test]
    fn the_content_is_960_by_600_and_linux_adds_its_frame() {
        let min = |style| options(style).window_min_size;
        assert_eq!(
            min(PlatformStyle::Windows),
            Some(size(px(960.0), px(600.0)))
        );
        assert_eq!(min(PlatformStyle::Mac), Some(size(px(960.0), px(600.0))));
        // 10 px of shadow and 1 px of outline on each side.
        assert_eq!(min(PlatformStyle::Linux), Some(size(px(982.0), px(622.0))));
    }

    #[test]
    fn only_macos_moves_the_traffic_lights() {
        let light = |style| {
            options(style)
                .titlebar
                .and_then(|t| t.traffic_light_position)
        };
        assert_eq!(light(PlatformStyle::Mac), Some(point(px(14.0), px(14.0))));
        assert_eq!(light(PlatformStyle::Windows), None);
        assert_eq!(light(PlatformStyle::Linux), None);
    }

    #[test]
    fn only_linux_needs_a_transparent_window() {
        assert_eq!(
            options(PlatformStyle::Linux).window_background,
            WindowBackgroundAppearance::Transparent
        );
        assert_eq!(
            options(PlatformStyle::Windows).window_background,
            WindowBackgroundAppearance::Opaque
        );
        assert_eq!(
            options(PlatformStyle::Mac).window_background,
            WindowBackgroundAppearance::Opaque
        );
    }

    #[test]
    fn the_left_inset_clears_the_traffic_lights() {
        let inset = left_inset();
        if platform_style() == PlatformStyle::Mac {
            assert_eq!(inset, px(82.0));
        } else {
            assert_eq!(inset, px(16.0));
        }
    }
}
