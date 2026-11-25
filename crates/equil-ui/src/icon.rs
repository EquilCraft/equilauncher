//! Lucide icons (stroke 2) and the window-button glyphs, compiled in.

use gpui::{Styled, Svg, svg};

use crate::theme::size;

macro_rules! icons {
    ($($variant:ident => $file:literal),+ $(,)?) => {
        /// An embedded icon. The SVGs live in `assets/icons/`.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum IconName {
            $($variant),+
        }

        impl IconName {
            /// Every icon, in declaration order.
            pub const ALL: &'static [IconName] = &[$(IconName::$variant),+];

            /// The asset path, as `Assets` resolves it and `svg().path()` takes it.
            pub const fn path(self) -> &'static str {
                match self {
                    $(IconName::$variant => concat!("icons/", $file, ".svg")),+
                }
            }

            /// The SVG source.
            pub const fn svg_bytes(self) -> &'static [u8] {
                match self {
                    $(IconName::$variant => {
                        include_bytes!(concat!("../assets/icons/", $file, ".svg"))
                    }),+
                }
            }
        }
    };
}

icons! {
    AlertCircle => "alert-circle",
    AlertTriangle => "alert-triangle",
    ArrowLeft => "arrow-left",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronRight => "chevron-right",
    Copy => "copy",
    ExternalLink => "external-link",
    Folder => "folder",
    Info => "info",
    Key => "key",
    Link => "link",
    Loader => "loader",
    Play => "play",
    Plus => "plus",
    RefreshCw => "refresh-cw",
    Server => "server",
    Settings => "settings",
    Terminal => "terminal",
    Trash => "trash",
    UserPlus => "user-plus",
    WifiOff => "wifi-off",
    X => "x",
    WinMinimize => "win-minimize",
    WinMaximize => "win-maximize",
    WinRestore => "win-restore",
    WinClose => "win-close",
}

/// A 14 px icon in the current text colour. Change the size with `.size(..)`
/// (12 px in small buttons, 16 px for the settings button and dialogs).
pub fn icon(name: IconName) -> Svg {
    svg().path(name.path()).size(size::ICON).flex_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_unique_and_under_icons() {
        let mut seen = std::collections::HashSet::new();
        for name in IconName::ALL {
            assert!(name.path().starts_with("icons/"));
            assert!(name.path().ends_with(".svg"));
            assert!(seen.insert(name.path()), "duplicate {}", name.path());
        }
        assert_eq!(IconName::ALL.len(), 27);
    }

    #[test]
    fn every_icon_is_an_svg_in_the_current_colour() {
        for name in IconName::ALL {
            let text = std::str::from_utf8(name.svg_bytes()).unwrap();
            assert!(text.starts_with("<svg"), "{}", name.path());
            assert!(text.contains("currentColor"), "{}", name.path());
        }
    }
}
