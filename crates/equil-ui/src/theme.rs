//! Design tokens (GUI design §3.1–§3.4) and the type styles of §3.2.

use std::sync::{Arc, OnceLock};

use gpui::{
    App, FontFallbacks, FontFeatures, FontWeight, Global, Hsla, Rgba, SharedString, Styled, px, rgb,
};

use crate::components::{BrandFont, BrandFonts};

/// Family name of the embedded UI font (Inter).
pub const UI_FONT: &str = "Inter";
/// Family name of the embedded monospaced font (JetBrains Mono).
pub const MONO_FONT: &str = "JetBrains Mono";

/// The project's default gold (`#f0bb3b`).
const DEFAULT_GOLD: u32 = 0x00f0_bb3b;
/// How far `gold_text` is mixed from the gold towards white.
const GOLD_TEXT_MIX: f32 = 0.47;

/// Every colour token. The tones made from the gold follow a project's own
/// gold (`Theme::new`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub bg: Hsla,
    pub side: Hsla,
    pub surface: Hsla,
    pub surface_2: Hsla,
    pub raised: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub text: Hsla,
    pub ivory: Hsla,
    pub muted: Hsla,
    pub gold: Hsla,
    pub gold_text: Hsla,
    pub gold_tint_7: Hsla,
    pub gold_tint_20: Hsla,
    pub gold_tint_35: Hsla,
    /// Selected text: the gold at 30 %; the text keeps its colour.
    pub selection: Hsla,
    pub amethyst: Hsla,
    pub amethyst_fill: Hsla,
    pub amethyst_line: Hsla,
    pub amethyst_text: Hsla,
    pub red: Hsla,
    pub amber: Hsla,
    pub green: Hsla,
    /// The flat 70 % black behind modals (GPUI has no blur).
    pub overlay: Hsla,
}

impl Theme {
    /// The fixed tokens plus the tones derived from `gold`.
    pub fn new(gold: Rgba) -> Self {
        let amethyst = rgb(0x00b4_64e8);
        let gold = Rgba { a: 1.0, ..gold };
        Self {
            bg: rgb(0x0002_0202).into(),
            side: rgb(0x0005_0505).into(),
            surface: rgb(0x000a_0a0b).into(),
            surface_2: rgb(0x000e_0e0f).into(),
            raised: rgb(0x0015_1515).into(),
            line: rgb(0x0025_211d).into(),
            line_strong: rgb(0x003a_332a).into(),
            text: rgb(0x00ec_e8e1).into(),
            ivory: rgb(0x00e6_dfd1).into(),
            muted: rgb(0x008f_8b84).into(),
            gold: gold.into(),
            gold_text: mix(gold.into(), rgb(0x00ff_ffff).into(), GOLD_TEXT_MIX),
            gold_tint_7: gold.alpha(0.07).into(),
            gold_tint_20: gold.alpha(0.20).into(),
            gold_tint_35: gold.alpha(0.35).into(),
            selection: gold.alpha(0.30).into(),
            amethyst: amethyst.into(),
            amethyst_fill: amethyst.alpha(0.10).into(),
            amethyst_line: amethyst.alpha(0.40).into(),
            amethyst_text: rgb(0x00e6_d2f5).into(),
            red: rgb(0x00ff_6467).into(),
            amber: rgb(0x00fe_9a00).into(),
            green: rgb(0x009a_f26f).into(),
            overlay: Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.70,
            }
            .into(),
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(rgb(DEFAULT_GOLD))
    }
}

impl Global for Theme {}

/// The active theme. Call `cx.set_global(Theme::default())` at start-up.
///
/// Falls back to the default theme if none was set, so a missing global never
/// takes a window down.
pub fn theme(cx: &App) -> &Theme {
    static FALLBACK: std::sync::OnceLock<Theme> = std::sync::OnceLock::new();
    cx.try_global::<Theme>()
        .unwrap_or_else(|| FALLBACK.get_or_init(Theme::default))
}

/// `base` with `share` of `tint` mixed in, opaque.
pub fn mix(base: Hsla, tint: Hsla, share: f32) -> Hsla {
    let (base, tint) = (Rgba::from(base), Rgba::from(tint));
    Rgba {
        r: base.r + (tint.r - base.r) * share,
        g: base.g + (tint.g - base.g) * share,
        b: base.b + (tint.b - base.b) * share,
        a: 1.0,
    }
    .into()
}

/// Sizes of §3.4, in logical pixels.
pub mod size {
    use gpui::{Pixels, px};

    // Grid and paddings.
    pub const GRID: Pixels = px(8.0);
    pub const GRID_TIGHT: Pixels = px(4.0);
    pub const TITLE_BAR_PAD_LEFT: Pixels = px(16.0);
    pub const CONTENT_PAD: Pixels = px(28.0);
    pub const SERVER_LIST_PAD: Pixels = px(8.0);

    // The window of the mockups.
    pub const WINDOW_W: Pixels = px(960.0);
    pub const WINDOW_H: Pixels = px(600.0);

    // Title bar.
    pub const TITLE_BAR_H: Pixels = px(40.0);
    pub const TITLE_BAR_BUTTON: Pixels = px(28.0);
    pub const WIN_BUTTON_W: Pixels = px(46.0);
    pub const WIN_BUTTON_H: Pixels = px(40.0);
    pub const LINUX_BUTTON: Pixels = px(20.0);

    // Server list.
    pub const SERVER_LIST_W: Pixels = px(220.0);
    pub const SERVER_CARD_H: Pixels = px(44.0);
    pub const SERVER_CARD_GAP: Pixels = px(6.0);
    pub const TAB_H: Pixels = px(32.0);

    // Content.
    pub const MOD_ROW_H: Pixels = px(46.0);
    pub const SWITCH_W: Pixels = px(30.0);
    pub const SWITCH_H: Pixels = px(16.0);
    pub const ACTION_ZONE_H: Pixels = px(64.0);
    pub const PLAY_W: Pixels = px(168.0);
    pub const PLAY_H: Pixels = px(40.0);

    // Controls.
    pub const BUTTON_H: Pixels = px(32.0);
    pub const BUTTON_SM_H: Pixels = px(26.0);
    pub const INPUT_H: Pixels = px(34.0);
    pub const CODE_FIELD_H: Pixels = px(44.0);

    // Cards and dialogs.
    pub const LOGIN_CARD_W: Pixels = px(340.0);
    pub const LOGIN_CARD_PAD: Pixels = px(22.0);
    pub const DIALOG_W: Pixels = px(400.0);
    pub const DIALOG_PAD: Pixels = px(20.0);
    pub const SETTINGS_W: Pixels = px(480.0);
    pub const POPOVER_W: Pixels = px(264.0);
    pub const POPOVER_ROW_H: Pixels = px(40.0);

    // Logs view.
    pub const LOGS_HEADER_H: Pixels = px(40.0);
    pub const LOGS_TAB_H: Pixels = px(36.0);

    // Prestarter window.
    pub const PRESTARTER_W: Pixels = px(380.0);
    pub const PRESTARTER_H: Pixels = px(236.0);

    // Radii: small buttons and chips, inputs and rows, lists and popovers,
    // cards and dialogs.
    pub const RADIUS_SM: Pixels = px(6.0);
    pub const RADIUS_MD: Pixels = px(8.0);
    pub const RADIUS_LG: Pixels = px(10.0);
    pub const RADIUS_XL: Pixels = px(12.0);

    // Icons: default, inside small buttons, settings button and dialogs.
    pub const ICON: Pixels = px(14.0);
    pub const ICON_SM: Pixels = px(12.0);
    pub const ICON_LG: Pixels = px(16.0);

    // Skin heads: in the server list, in the action zone / chip / log tabs,
    // in the account popover; the overlap and the ring of a stack of heads.
    pub const HEAD_SM: Pixels = px(16.0);
    pub const HEAD_MD: Pixels = px(20.0);
    pub const HEAD_LG: Pixels = px(24.0);
    pub const HEAD_OVERLAP: Pixels = px(5.0);
    pub const HEAD_RING: Pixels = px(2.0);
}

/// One font family of the type styles: the name and, when it is a project's,
/// the embedded family to fall back to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Family {
    name: SharedString,
    fallbacks: Option<FontFallbacks>,
}

impl Family {
    /// The embedded `default`, or the project's family with the embedded one
    /// behind it.
    fn new(project: Option<&BrandFont>, default: &'static str) -> Self {
        match project {
            Some(font) => Self {
                name: font.family.clone(),
                fallbacks: Some(FontFallbacks::from_fonts(vec![default.to_owned()])),
            },
            None => Self {
                name: default.into(),
                fallbacks: None,
            },
        }
    }

    /// Sets this family on `element` and its children.
    pub fn apply<S: Styled>(&self, mut element: S) -> S {
        let text = element.text_style();
        text.font_family = Some(self.name.clone());
        text.font_fallbacks = self.fallbacks.clone();
        element
    }
}

/// The families of the UI and the monospaced text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Families {
    pub ui: Family,
    pub mono: Family,
}

impl Families {
    pub fn new(fonts: &BrandFonts) -> Self {
        Self {
            ui: Family::new(fonts.ui.as_ref(), UI_FONT),
            mono: Family::new(fonts.mono.as_ref(), MONO_FONT),
        }
    }
}

static FAMILIES: OnceLock<Families> = OnceLock::new();

/// Fixes the families for the process; `start_app` calls it once, before any
/// view is drawn. A later call changes nothing.
pub fn set_families(fonts: &BrandFonts) {
    // `TypeStyle` has no `cx` to read them from, so they live here.
    if FAMILIES.set(Families::new(fonts)).is_err() {
        tracing::warn!("the font families are already set");
    }
}

/// The families in use: the embedded ones until `set_families` runs.
pub fn families() -> &'static Families {
    FAMILIES.get_or_init(|| Families::new(&BrandFonts::default()))
}

/// OpenType features that turn tabular figures on (`tnum`).
pub fn tnum_features() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_string(), 1)]))
}

/// The type scale of §3.2. Each style sets the family, size, line height and
/// weight; colours are the caller's.
pub trait TypeStyle: Styled + Sized {
    /// 24/30, 300: the selected server, the project name.
    fn text_title(self) -> Self {
        families()
            .ui
            .apply(self)
            .text_size(px(24.0))
            .line_height(px(30.0))
            .font_weight(FontWeight::LIGHT)
    }

    /// 16/22, 600: login and error card titles, the empty state.
    fn text_heading(self) -> Self {
        families()
            .ui
            .apply(self)
            .text_size(px(16.0))
            .line_height(px(22.0))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// 14/20, 600: every dialog and modal title.
    fn text_dialog_title(self) -> Self {
        families()
            .ui
            .apply(self)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .font_weight(FontWeight::SEMIBOLD)
    }

    /// 13/18, 400: text and buttons (callers raise it to 500 or 600).
    fn text_body(self) -> Self {
        families()
            .ui
            .apply(self)
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(FontWeight::NORMAL)
    }

    /// 12/16, 400: descriptions, hints, field labels.
    fn text_secondary(self) -> Self {
        families()
            .ui
            .apply(self)
            .text_size(px(12.0))
            .line_height(px(16.0))
            .font_weight(FontWeight::NORMAL)
    }

    /// 11/14, 400: versions, account states, tags.
    fn text_small(self) -> Self {
        families()
            .ui
            .apply(self)
            .text_size(px(11.0))
            .line_height(px(14.0))
            .font_weight(FontWeight::NORMAL)
    }

    /// Mono 12/18: logs and the code field (which sets 20 itself).
    fn text_mono(self) -> Self {
        families()
            .mono
            .apply(self)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .font_weight(FontWeight::NORMAL)
    }

    /// The family of the UI text, without the rest of a style.
    fn font_ui(self) -> Self {
        families().ui.apply(self)
    }

    /// The monospaced family, without the rest of a style.
    fn font_mono(self) -> Self {
        families().mono.apply(self)
    }

    /// Tabular figures, for numbers that change in place.
    fn tnum(self) -> Self {
        self.font_features(tnum_features())
    }
}

impl<T: Styled + Sized> TypeStyle for T {}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{div, rgba};

    fn rgba_of(c: Hsla) -> Rgba {
        Rgba::from(c)
    }

    fn assert_rgb(c: Hsla, expected: u32) {
        let got = rgba_of(c);
        let want = rgb(expected);
        for (g, w) in [(got.r, want.r), (got.g, want.g), (got.b, want.b)] {
            assert!((g - w).abs() < 1e-3, "{got:?} vs {want:?}");
        }
        assert!((got.a - 1.0).abs() < 1e-3, "{got:?} is not opaque");
    }

    fn assert_tint(c: Hsla, gold: Rgba, alpha: f32) {
        let got = rgba_of(c);
        for (g, w) in [(got.r, gold.r), (got.g, gold.g), (got.b, gold.b)] {
            assert!((g - w).abs() < 1e-3, "{got:?} vs {gold:?}");
        }
        assert!((got.a - alpha).abs() < 1e-3, "alpha {} vs {alpha}", got.a);
    }

    #[test]
    fn fixed_tokens_match_the_design() {
        let t = Theme::default();
        assert_rgb(t.bg, 0x020202);
        assert_rgb(t.side, 0x050505);
        assert_rgb(t.surface, 0x0a0a0b);
        assert_rgb(t.surface_2, 0x0e0e0f);
        assert_rgb(t.raised, 0x151515);
        assert_rgb(t.line, 0x25211d);
        assert_rgb(t.line_strong, 0x3a332a);
        assert_rgb(t.text, 0xece8e1);
        assert_rgb(t.ivory, 0xe6dfd1);
        assert_rgb(t.muted, 0x8f8b84);
        assert_rgb(t.gold, 0xf0bb3b);
        assert_rgb(t.amethyst, 0xb464e8);
        assert_rgb(t.amethyst_text, 0xe6d2f5);
        assert_rgb(t.red, 0xff6467);
        assert_rgb(t.amber, 0xfe9a00);
        assert_rgb(t.green, 0x9af26f);
        assert_tint(t.amethyst_fill, rgb(0xb464e8), 0.10);
        assert_tint(t.amethyst_line, rgb(0xb464e8), 0.40);
        assert_tint(t.overlay, rgb(0x000000), 0.70);
    }

    #[test]
    fn default_gold_tones() {
        let t = Theme::default();
        let gold = rgb(0xf0bb3b);
        assert_tint(t.gold_tint_7, gold, 0.07);
        assert_tint(t.gold_tint_20, gold, 0.20);
        assert_tint(t.gold_tint_35, gold, 0.35);
        assert_tint(t.selection, gold, 0.30);
        // mix(gold, white, 0.47)
        assert_rgb(t.gold_text, 0xf7db97);
    }

    #[test]
    fn tones_follow_another_gold() {
        let gold = rgb(0x3366cc);
        let t = Theme::new(gold);
        assert_rgb(t.gold, 0x3366cc);
        assert_tint(t.gold_tint_7, gold, 0.07);
        assert_tint(t.gold_tint_20, gold, 0.20);
        assert_tint(t.gold_tint_35, gold, 0.35);
        assert_tint(t.selection, gold, 0.30);
        // 0x33 = 51, 0x66 = 102, 0xcc = 204; each moves 47 % towards 255.
        let mixed = rgba_of(t.gold_text);
        assert!((mixed.r * 255.0 - (51.0 + 204.0 * 0.47)).abs() < 0.6);
        assert!((mixed.g * 255.0 - (102.0 + 153.0 * 0.47)).abs() < 0.6);
        assert!((mixed.b * 255.0 - (204.0 + 51.0 * 0.47)).abs() < 0.6);
        // Fixed tokens do not move with the gold.
        assert_eq!(t.bg, Theme::default().bg);
        assert_eq!(t.red, Theme::default().red);
    }

    #[test]
    fn a_gold_with_alpha_still_gives_opaque_gold() {
        let t = Theme::new(rgba(0xf0bb3b80));
        assert_rgb(t.gold, 0xf0bb3b);
        assert_tint(t.selection, rgb(0xf0bb3b), 0.30);
    }

    #[test]
    fn mixing_nothing_and_everything_gives_the_ends() {
        let (a, b): (Hsla, Hsla) = (rgb(0x0000_0000).into(), rgb(0x00ff_ffff).into());
        assert_eq!(Rgba::from(mix(a, b, 0.0)).r, 0.0);
        assert!((Rgba::from(mix(a, b, 1.0)).r - 1.0).abs() < 1e-4);
    }

    #[test]
    fn mixing_is_linear_and_opaque() {
        let (a, b): (Hsla, Hsla) = (rgb(0x0020_4060).into(), rgba(0x80a0_c0e0).into());
        let got = Rgba::from(mix(a, b, 0.25));
        let (a, b) = (Rgba::from(a), Rgba::from(b));
        assert!((got.g - (a.g + (b.g - a.g) * 0.25)).abs() < 1e-4);
        assert_eq!(got.a, 1.0);
    }

    #[test]
    fn type_styles_set_family_size_and_weight() {
        let mut heading = div().text_heading();
        let style = heading.style().text.clone();
        assert_eq!(style.font_family.as_deref(), Some(UI_FONT));
        assert_eq!(style.font_size, Some(px(16.0).into()));
        assert_eq!(style.font_weight, Some(FontWeight::SEMIBOLD));

        let mut mono = div().text_mono();
        assert_eq!(mono.style().text.font_family.as_deref(), Some(MONO_FONT));
        assert_eq!(mono.style().text.font_size, Some(px(12.0).into()));
    }

    fn project_font(family: &str) -> BrandFont {
        BrandFont {
            family: family.to_owned().into(),
            files: Vec::new(),
        }
    }

    #[test]
    fn the_embedded_families_are_the_default() {
        let families = Families::new(&BrandFonts::default());
        let mut ui = families.ui.apply(div());
        let ui = &ui.style().text;
        assert_eq!(ui.font_family.as_deref(), Some(UI_FONT));
        assert!(ui.font_fallbacks.is_none());
        let mut mono = families.mono.apply(div());
        let mono = &mono.style().text;
        assert_eq!(mono.font_family.as_deref(), Some(MONO_FONT));
        assert!(mono.font_fallbacks.is_none());
    }

    #[test]
    fn a_project_family_puts_the_embedded_one_behind_it() {
        let fonts = BrandFonts {
            ui: Some(project_font("Cinzel")),
            mono: None,
        };
        let families = Families::new(&fonts);
        let mut ui = families.ui.apply(div());
        let ui = &ui.style().text;
        assert_eq!(ui.font_family.as_deref(), Some("Cinzel"));
        let behind = ui.font_fallbacks.as_ref().map(|f| f.fallback_list());
        assert_eq!(behind, Some([UI_FONT.to_owned()].as_slice()));
        // The mono family stays the embedded one.
        let mut mono = families.mono.apply(div());
        let mono = &mono.style().text;
        assert_eq!(mono.font_family.as_deref(), Some(MONO_FONT));
        assert!(mono.font_fallbacks.is_none());

        let fonts = BrandFonts {
            ui: None,
            mono: Some(project_font("Fira Code")),
        };
        let mut mono = Families::new(&fonts).mono.apply(div());
        let mono = &mono.style().text;
        assert_eq!(mono.font_family.as_deref(), Some("Fira Code"));
        let behind = mono.font_fallbacks.as_ref().map(|f| f.fallback_list());
        assert_eq!(behind, Some([MONO_FONT.to_owned()].as_slice()));
    }

    #[test]
    fn tnum_turns_the_feature_on() {
        let features = tnum_features();
        assert_eq!(features.tag_value_list(), [("tnum".to_string(), 1)]);
        let mut el = div().tnum();
        assert!(el.style().text.font_features.is_some());
    }
}
