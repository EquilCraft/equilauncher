//! The login window's composition (GUI design §5): no top bar, the window
//! buttons float over a warm gradient, the brand sits on the left and the
//! card on the right. The splash is a centred composition on the same ground.

use gpui::{
    AnyElement, App, Entity, FontWeight, Hsla, IntoElement, ParentElement, Rgba, SharedString,
    Styled, Window, div, linear_color_stop, linear_gradient, px,
};

use super::lifecycle::close_handler;
use super::model::LauncherModel;
use crate::components::{brand_mark, demo_badge};
use crate::frame::floating_controls;
use crate::theme::{TypeStyle, theme};

/// The stage is laid out as in the 960 px mockup, and centred in wider and
/// narrower windows.
const STAGE_W: f32 = 960.0;
/// The first step's card is about this tall; the stage is centred on it and
/// taller steps grow downwards.
const STAGE_H: f32 = 280.0;
/// Where the card starts: the brand column ends here.
const CARD_X: f32 = 450.0;
/// The mark's tip is light, so the brand block sits this much above the
/// geometric centre.
const BRAND_LIFT: f32 = 4.0;
const LOGO_H: f32 = 100.0;
/// The neutral "eq" tile of a build without a logo.
const TILE_H: f32 = 88.0;
const BRAND_GAP: f32 = 16.0;
/// How much of the gold tints the top of the ground.
const GLOW_SHARE: f32 = 0.08;
/// The ground reaches its dark end at this share of the height.
const GROUND_STOP: f32 = 0.6;

/// The height of the brand mark on the login: the logo, or the tile.
pub fn mark_height(has_logo: bool) -> f32 {
    if has_logo { LOGO_H } else { TILE_H }
}

/// `base` with `share` of `tint` mixed in.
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

/// The name shown with the mark: the branding's, else the backend's, else the
/// build's own.
pub fn brand_name(model: &LauncherModel) -> SharedString {
    model
        .config
        .branding
        .name
        .clone()
        .or_else(|| {
            model
                .meta
                .as_ref()
                .map(|meta| SharedString::from(meta.project.name.clone()))
        })
        .unwrap_or_else(|| SharedString::from(model.config.project_name.clone()))
}

/// The ground of a window without a top bar, with the floating window buttons
/// over `content`.
fn ground(
    model: &Entity<LauncherModel>,
    content: AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *theme(cx);
    let top = mix(t.bg, t.gold, GLOW_SHARE);
    let controls = floating_controls(close_handler(model), window, cx);
    div()
        .relative()
        .size_full()
        .overflow_hidden()
        .bg(linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(t.bg, GROUND_STOP),
        ))
        .child(content)
        .child(controls)
        .into_any_element()
}

/// The login window: the brand on the left, `card` on the right. Used by the
/// login, the demo setup and the start errors.
pub fn login_layout(
    model: &Entity<LauncherModel>,
    card: AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = *theme(cx);
    let (name, has_logo, badge, branding) = {
        let model = model.read(cx);
        (
            brand_name(model),
            model.config.branding.logo.is_some(),
            demo_badge(&model.config.branding, cx),
            model.config.branding.clone(),
        )
    };
    let side = div()
        .absolute()
        .top(px(-BRAND_LIFT))
        .left_0()
        .w(px(CARD_X))
        .h(px(STAGE_H))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(BRAND_GAP))
        .child(brand_mark(&branding, px(mark_height(has_logo)), window))
        .child(
            div()
                .text_title()
                .font_weight(FontWeight::LIGHT)
                .text_color(t.ivory)
                .child(name),
        )
        .children(badge);
    // The stage is centred, and its fixed-height box sits between two equal
    // spacers; the card hangs from its top and may grow past its bottom.
    let stage = div()
        .relative()
        .flex_none()
        .w(px(STAGE_W))
        .h(px(STAGE_H))
        .child(side)
        .child(div().absolute().top_0().left(px(CARD_X)).child(card));
    let content = div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .child(div().flex_1())
        .child(stage)
        .child(div().flex_1());
    ground(model, content.into_any_element(), window, cx)
}

/// The splash: `content` centred on the ground of the login window, a little
/// above the centre for the mark's light tip.
pub fn splash_layout(
    model: &Entity<LauncherModel>,
    content: AnyElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let centred = div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .pb(px(16.0))
        .child(content);
    ground(model, centred.into_any_element(), window, cx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::rgb;

    #[test]
    fn a_logo_is_100_px_and_the_tile_88() {
        assert_eq!(mark_height(true), 100.0);
        assert_eq!(mark_height(false), 88.0);
    }

    #[test]
    fn the_stage_matches_the_mockup_margins() {
        // The card ends at 790 and the brand block, 110 px wide, starts at 170.
        assert_eq!(CARD_X + 340.0, 790.0);
        assert_eq!(STAGE_W - (CARD_X + 340.0), 170.0);
        assert_eq!(CARD_X / 2.0 - 55.0, 170.0);
    }

    #[test]
    fn the_glow_of_the_default_gold_is_the_mockups_top_colour() {
        let top = Rgba::from(mix(rgb(0x0002_0202).into(), rgb(0x00f0_bb3b).into(), 0.08));
        let want = rgb(0x0014_1008);
        for (got, want) in [(top.r, want.r), (top.g, want.g), (top.b, want.b)] {
            assert!((got - want).abs() < 0.02, "{top:?} vs {want:?}");
        }
    }

    #[test]
    fn mixing_nothing_and_everything_gives_the_ends() {
        let (a, b): (Hsla, Hsla) = (rgb(0x0000_0000).into(), rgb(0x00ff_ffff).into());
        assert_eq!(Rgba::from(mix(a, b, 0.0)).r, 0.0);
        assert!((Rgba::from(mix(a, b, 1.0)).r - 1.0).abs() < 1e-4);
    }
}
