//! The brand: what a project supplies (name, logo, gold, tray icon, fonts) and
//! the mark drawn from it, on its backlight (§3.5).

use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    AnyElement, App, DevicePixels, FontWeight, Global, Image, IntoElement, ParentElement, Pixels,
    RenderImage, RenderOnce, Rgba, SharedString, Styled, SvgSize, Window, div, img, px,
};

use crate::components::tag::{TagKind, tag};
use crate::i18n::t;
use crate::images::{self, ImageError};
use crate::theme::theme;

/// The aspect (width over height) of the demo's own mark: 1707 x 1793. A
/// project's logo brings its own.
#[cfg(test)]
const DEMO_ASPECT: f32 = 1707.0 / 1793.0;
/// The backlight is this many times the mark's height.
const BACKLIGHT_RATIO: f32 = 1.7;
/// Where the backlight is centred, as a share of the mark's height.
const BACKLIGHT_CENTER: f32 = 0.52;
/// The backlight shows from this mark height (px) up.
const BACKLIGHT_MIN_HEIGHT: f32 = 48.0;

/// A backlight picture scaled for one logo height at one pixel scale, built
/// once.
#[derive(Clone)]
pub struct BacklightImage {
    /// The logo's height, in logical pixels, this picture is made for.
    pub logo_height: u32,
    /// 1 or 2: the picture holds `1.7 * logo_height * scale` pixels a side.
    pub scale: u32,
    pub image: Arc<Image>,
}

impl BacklightImage {
    /// A backlight from its PNG bytes.
    pub fn new(logo_height: u32, scale: u32, png: Vec<u8>) -> Result<Self, ImageError> {
        Ok(Self {
            logo_height,
            scale,
            image: images::png(png)?,
        })
    }
}

/// A project's logo: the mark and its backlights, each built once.
#[derive(Clone)]
pub struct Logo {
    pub mark: Arc<Image>,
    /// Width over height of the mark: its width follows its height.
    pub aspect: f32,
    pub backlight: Vec<BacklightImage>,
}

impl Logo {
    /// A logo from the mark's SVG bytes, its aspect (width over height) and
    /// its backlights.
    pub fn new(
        mark_svg: Vec<u8>,
        aspect: f32,
        backlight: Vec<BacklightImage>,
    ) -> Result<Self, ImageError> {
        if !(aspect.is_finite() && aspect > 0.0) {
            return Err(ImageError::Failed(format!(
                "the logo's aspect {aspect} is not positive"
            )));
        }
        Ok(Self {
            mark: images::svg(mark_svg)?,
            aspect,
            backlight,
        })
    }
}

/// One font family a project supplies: its name and its files (weight and
/// bytes), compiled into the binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrandFont {
    pub family: SharedString,
    pub files: Vec<(u16, &'static [u8])>,
}

/// The project's fonts. A missing one keeps the embedded Inter or JetBrains
/// Mono.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrandFonts {
    pub ui: Option<BrandFont>,
    pub mono: Option<BrandFont>,
}

/// The project's branding. A missing part falls back to the demo look.
#[derive(Clone, Default)]
pub struct Branding {
    /// Overrides the name the backend reports.
    pub name: Option<SharedString>,
    pub logo: Option<Logo>,
    pub gold: Option<Rgba>,
    /// Shows the permanent "Demo" badge.
    pub demo: bool,
    pub tray_icon_png: Option<Arc<[u8]>>,
    /// The app icon, a PNG. GPUI takes a window icon only on X11; elsewhere
    /// the system finds the icon in the program.
    pub icon_png: Option<Arc<[u8]>>,
    pub fonts: BrandFonts,
}

impl Branding {
    /// The demo build: no logo, the neutral "eq" tile, the badge on.
    pub fn demo() -> Self {
        Self {
            demo: true,
            ..Self::default()
        }
    }
}

/// The side of the backlight for a mark `height` tall, and the distance of its
/// centre from the mark's top: 48 gives 82, 100 gives 170, 116 gives 197.
pub fn backlight_box(height: f32) -> (f32, f32) {
    (
        (height * BACKLIGHT_RATIO).round(),
        height * BACKLIGHT_CENTER,
    )
}

/// The width of a mark `height` tall whose width over height is `aspect`.
pub fn mark_width(height: f32, aspect: f32) -> f32 {
    height * aspect
}

/// The size in device pixels of a mark `width` x `height` at `scale_factor`,
/// at least 1 x 1.
fn device_size(width: f32, height: f32, scale_factor: f32) -> (u32, u32) {
    // A mark is at most a few hundred pixels: the casts cannot overflow.
    let side = |v: f32| (v * scale_factor).round().max(1.0) as u32;
    (side(width), side(height))
}

/// The marks drawn so far, by the SVG's image id and the size in device
/// pixels; `None` for a mark that cannot be drawn.
#[derive(Default)]
struct MarkRasters(HashMap<(u64, u32, u32), Option<Arc<RenderImage>>>);

impl Global for MarkRasters {}

/// The mark drawn at exactly `size` device pixels, built once per size.
/// GPUI draws an SVG image at twice the SVG's own size and the GPU shrinks
/// it to the element, which for a logo of 1700 px drawn 100 px tall leaves
/// the edges jagged and drops its thin lines. `None` if it cannot be drawn.
fn mark_raster(mark: &Image, size: (u32, u32), cx: &mut App) -> Option<Arc<RenderImage>> {
    let key = (mark.id, size.0, size.1);
    if let Some(found) = cx.default_global::<MarkRasters>().0.get(&key) {
        return found.clone();
    }
    let renderer = cx.svg_renderer();
    let exact = gpui::size(
        DevicePixels(i32::try_from(size.0).unwrap_or(i32::MAX)),
        DevicePixels(i32::try_from(size.1).unwrap_or(i32::MAX)),
    );
    let raster = match renderer
        .parse_svg(&mark.bytes)
        .and_then(|svg| renderer.render_parsed(&svg, SvgSize::ExactSize(exact)))
    {
        Ok(raster) => Some(raster),
        Err(error) => {
            tracing::warn!("cannot draw the logo at {}x{} px: {error}", size.0, size.1);
            None
        }
    };
    cx.default_global::<MarkRasters>()
        .0
        .insert(key, raster.clone());
    raster
}

/// The backlight made for this height, at `scale` or else at 1 x.
pub fn pick_backlight(
    images: &[BacklightImage],
    height: u32,
    scale: u32,
) -> Option<&BacklightImage> {
    let find = |s: u32| {
        images
            .iter()
            .find(|b| b.logo_height == height && b.scale == s)
    };
    find(scale).or_else(|| find(1))
}

/// The amber "Demo" badge to put after the name, in a demo build.
pub fn demo_badge(branding: &Branding, cx: &App) -> Option<AnyElement> {
    branding
        .demo
        .then(|| tag(t(cx, "common-demo-badge"), TagKind::Demo).into_any_element())
}

#[derive(IntoElement)]
struct BrandMark {
    logo: Option<Logo>,
    height: f32,
    /// 1 or 2, for the backlight.
    scale: u32,
    scale_factor: f32,
}

/// The mark `height` tall: the logo over its backlight (from 48 px up), or the
/// "eq" tile without a logo. `window` tells the pixel scale.
pub fn brand_mark(branding: &Branding, height: Pixels, window: &Window) -> AnyElement {
    let scale_factor = window.scale_factor();
    let scale = if scale_factor > 1.0 { 2 } else { 1 };
    BrandMark {
        logo: branding.logo.clone(),
        height: f32::from(height),
        scale,
        scale_factor,
    }
    .into_any_element()
}

impl RenderOnce for BrandMark {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let h = self.height;
        let Some(logo) = self.logo else {
            let t = theme(cx);
            return div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(h))
                .rounded(px((h * 0.22).max(3.0)))
                .bg(t.raised)
                .text_color(t.text)
                .text_size(px(h * 0.5))
                .line_height(px(h))
                .font_weight(FontWeight::SEMIBOLD)
                .child("eq")
                .into_any_element();
        };
        // The mark is sized in whole device pixels, so that its raster lies
        // on the screen's pixels one to one.
        let sf = self.scale_factor;
        let device = device_size(mark_width(h, logo.aspect), h, sf);
        let w = device.0 as f32 / sf;
        let mut root = div()
            .relative()
            .flex_none()
            .w(px(w))
            .h(px(device.1 as f32 / sf));
        if h >= BACKLIGHT_MIN_HEIGHT {
            let (side, center_y) = backlight_box(h);
            let picked = pick_backlight(&logo.backlight, h.round() as u32, self.scale);
            if let Some(picked) = picked {
                root = root.child(
                    div()
                        .absolute()
                        .left(px(w / 2.0 - side / 2.0))
                        .top(px(center_y - side / 2.0))
                        .size(px(side))
                        .child(img(Arc::clone(&picked.image)).size(px(side))),
                );
            }
        }
        let mark = match mark_raster(&logo.mark, device, cx) {
            Some(raster) => img(raster),
            None => img(logo.mark),
        };
        root.child(mark.size_full().absolute().top_0().left_0())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::ImageFormat;

    use super::*;

    #[test]
    fn the_backlight_is_one_point_seven_times_the_mark() {
        assert_eq!(backlight_box(48.0).0, 82.0);
        assert_eq!(backlight_box(100.0).0, 170.0);
        assert_eq!(backlight_box(116.0).0, 197.0);
    }

    #[test]
    fn the_backlight_centres_on_the_marks_diamond() {
        assert!((backlight_box(100.0).1 - 52.0).abs() < 1e-4);
        assert!((backlight_box(48.0).1 - 24.96).abs() < 1e-3);
        assert!((backlight_box(116.0).1 - 60.32).abs() < 1e-3);
    }

    #[test]
    fn the_mark_keeps_its_proportions() {
        let w = mark_width(100.0, DEMO_ASPECT);
        assert!((w - 95.2).abs() < 0.1, "{w}");
    }

    #[test]
    fn the_mark_width_follows_the_logos_aspect() {
        assert_eq!(mark_width(48.0, 1.0), 48.0);
        assert_eq!(mark_width(100.0, 2.5), 250.0);
        assert!((mark_width(116.0, 0.5) - 58.0).abs() < 1e-4);
    }

    fn image(logo_height: u32, scale: u32) -> BacklightImage {
        BacklightImage {
            logo_height,
            scale,
            image: Arc::new(Image::from_bytes(ImageFormat::Png, vec![scale as u8])),
        }
    }

    #[test]
    fn the_backlight_matches_height_and_scale() {
        let all = [image(48, 1), image(48, 2), image(100, 1)];
        assert_eq!(pick_backlight(&all, 48, 2).map(|b| b.scale), Some(2));
        assert_eq!(pick_backlight(&all, 48, 1).map(|b| b.scale), Some(1));
        // No 2 x of this height: fall back to 1 x.
        assert_eq!(pick_backlight(&all, 100, 2).map(|b| b.scale), Some(1));
        assert!(pick_backlight(&all, 116, 1).is_none());
    }

    #[test]
    fn a_logo_is_built_once_from_its_bytes() {
        let png = [b"\x89PNG\r\n\x1a\n".as_slice(), b"x"].concat();
        let back = BacklightImage::new(100, 1, png).unwrap();
        let logo = Logo::new(b"<svg/>".to_vec(), 0.9, vec![back]).unwrap();
        assert_eq!(logo.aspect, 0.9);
        let copy = logo.clone();
        assert!(Arc::ptr_eq(&logo.mark, &copy.mark));
        assert!(Arc::ptr_eq(
            &logo.backlight[0].image,
            &copy.backlight[0].image
        ));
        assert!(Logo::new(Vec::new(), 1.0, Vec::new()).is_err());
        for aspect in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(Logo::new(b"<svg/>".to_vec(), aspect, Vec::new()).is_err());
        }
        assert!(BacklightImage::new(100, 1, b"nope".to_vec()).is_err());
    }

    #[test]
    fn the_mark_is_drawn_in_whole_device_pixels() {
        let w = mark_width(100.0, DEMO_ASPECT);
        assert_eq!(device_size(w, 100.0, 1.0), (95, 100));
        assert_eq!(device_size(w, 100.0, 2.0), (190, 200));
        assert_eq!(device_size(w, 100.0, 1.25), (119, 125));
        assert_eq!(device_size(0.1, 0.1, 1.0), (1, 1));
    }

    const SQUARE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="white"/></svg>"#;

    #[gpui::test]
    fn the_mark_is_rasterised_once_at_its_device_size(cx: &mut gpui::TestAppContext) {
        let logo = Logo::new(SQUARE.to_vec(), 1.0, Vec::new()).unwrap();
        cx.update(|cx| {
            let a = mark_raster(&logo.mark, (95, 100), cx).unwrap();
            assert_eq!(a.size(0), gpui::size(DevicePixels(95), DevicePixels(100)));
            let again = mark_raster(&logo.mark, (95, 100), cx).unwrap();
            assert!(Arc::ptr_eq(&a, &again));
            let b = mark_raster(&logo.mark, (190, 200), cx).unwrap();
            assert_eq!(b.size(0), gpui::size(DevicePixels(190), DevicePixels(200)));
        });
    }

    #[gpui::test]
    fn a_mark_that_cannot_be_drawn_has_no_raster(cx: &mut gpui::TestAppContext) {
        let logo = Logo::new(b"not an svg".to_vec(), 1.0, Vec::new()).unwrap();
        cx.update(|cx| assert!(mark_raster(&logo.mark, (10, 10), cx).is_none()));
    }

    #[test]
    fn the_demo_branding_has_no_logo_and_the_badge() {
        let b = Branding::demo();
        assert!(b.demo);
        assert!(b.logo.is_none());
        assert!(b.name.is_none() && b.gold.is_none() && b.tray_icon_png.is_none());
        assert!(b.icon_png.is_none());
        assert_eq!(b.fonts, BrandFonts::default());
    }
}
