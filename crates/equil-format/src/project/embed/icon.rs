//! The app icon: the logo drawn whole and centred on a transparent square, or
//! the built-in "eq" tile when there is no logo. The build writes it as a PNG
//! that the programs set as their window icon, and as a Windows resource file
//! that the linker puts into the `.exe`, where the shell and GPUI find it.

use image::{Rgba, RgbaImage};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Tree};

use super::backlight;

/// The resource file in `$OUT_DIR`.
pub const RES_FILE: &str = "icon.res";
/// The window icon PNG in `$OUT_DIR`.
pub const WINDOW_PNG_FILE: &str = "icon-128.png";
/// The side of the window icon. 128 keeps the X11 icon property under the
/// request limit of the core protocol, which 256 would exceed.
pub const WINDOW_SIDE: u32 = 128;
/// The sides in the resource: the shell's small and large icons at 100 % to
/// 200 %, and 256 for its largest views.
pub const RES_SIDES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

/// The built-in icon, `assets/icon/default.png`.
const BUILTIN_PNG: &[u8] = include_bytes!("../../../assets/icon/default.png");
/// From this side on, an image goes into the resource as a PNG, below it as a
/// DIB, as Windows' own icons do.
const PNG_FROM: u32 = 256;
/// The resource type of one icon image and of the group of them.
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
/// GPUI loads the icon group 1 for its windows; the shell shows the first.
const GROUP_ID: u16 = 1;
/// MOVEABLE | DISCARDABLE, and PURE for the group, as rc.exe writes them.
const ICON_FLAGS: u16 = 0x1010;
const GROUP_FLAGS: u16 = 0x1030;
const BITMAPINFOHEADER_SIZE: u32 = 40;

pub enum Source {
    Logo(Box<Tree>),
    Builtin(RgbaImage),
}

impl Source {
    pub fn logo(svg: &[u8]) -> Result<Self, String> {
        Tree::from_data(svg, &Options::default())
            .map(|tree| Self::Logo(Box::new(tree)))
            .map_err(|e| e.to_string())
    }

    pub fn builtin() -> Result<Self, String> {
        backlight::decode(BUILTIN_PNG).map(Self::Builtin)
    }

    /// The icon, `side` x `side`.
    pub fn render(&self, side: u32) -> Result<RgbaImage, String> {
        match self {
            Self::Logo(tree) => draw(tree, side),
            Self::Builtin(image) if image.dimensions() == (side, side) => Ok(image.clone()),
            Self::Builtin(image) => Ok(backlight::scale(image, side)),
        }
    }
}

/// Whether `svg` has text or raster images, which the icon leaves out: no
/// fonts are loaded for it and raster images are not decoded.
pub fn has_undrawn_parts(svg: &str) -> bool {
    svg.contains("<text") || svg.contains("<image")
}

/// `tree` scaled to fit `side` x `side` and centred.
fn draw(tree: &Tree, side: u32) -> Result<RgbaImage, String> {
    let mut pixmap =
        Pixmap::new(side, side).ok_or_else(|| format!("cannot draw a {side} px icon"))?;
    let size = tree.size();
    let canvas = side as f32;
    let scale = (canvas / size.width()).min(canvas / size.height());
    let dx = (canvas - size.width() * scale) / 2.0;
    let dy = (canvas - size.height() * scale) / 2.0;
    resvg::render(
        tree,
        Transform::from_row(scale, 0.0, 0.0, scale, dx, dy),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let c = pixel.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    RgbaImage::from_raw(side, side, rgba).ok_or_else(|| format!("cannot draw a {side} px icon"))
}

/// A Windows resource file with the icon group `GROUP_ID` made of `images`,
/// each a square.
pub fn res(images: &[RgbaImage]) -> Result<Vec<u8>, String> {
    let count = u16::try_from(images.len()).map_err(|_| "too many icon images".to_owned())?;
    let mut out = Vec::new();
    // The empty entry that marks a 32-bit resource file.
    entry(&mut out, 0, 0, 0, &[])?;
    let mut group = Vec::new();
    group.extend(0u16.to_le_bytes());
    group.extend(1u16.to_le_bytes()); // an icon, not a cursor
    group.extend(count.to_le_bytes());
    for (id, image) in (1..=count).zip(images) {
        let side = image.width();
        let data = if side >= PNG_FROM {
            backlight::encode(image)?
        } else {
            dib(image)
        };
        // A side of 256 is written as 0.
        let byte = u8::try_from(side).unwrap_or(0);
        group.extend([byte, byte, 0, 0]); // no palette
        group.extend(1u16.to_le_bytes()); // planes
        group.extend(32u16.to_le_bytes()); // bits a pixel
        group.extend(len32(&data)?.to_le_bytes());
        group.extend(id.to_le_bytes());
        entry(&mut out, RT_ICON, id, ICON_FLAGS, &data)?;
    }
    entry(&mut out, RT_GROUP_ICON, GROUP_ID, GROUP_FLAGS, &group)?;
    Ok(out)
}

/// One entry: a header with a numeric type and name, the language neutral,
/// then `data`, padded to a DWORD.
fn entry(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) -> Result<(), String> {
    out.extend(len32(data)?.to_le_bytes());
    out.extend(32u32.to_le_bytes()); // the header's size
    out.extend(0xffffu16.to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(0xffffu16.to_le_bytes());
    out.extend(name.to_le_bytes());
    out.extend(0u32.to_le_bytes()); // data version
    out.extend(flags.to_le_bytes());
    out.extend(0u16.to_le_bytes()); // language
    out.extend(0u32.to_le_bytes()); // version
    out.extend(0u32.to_le_bytes()); // characteristics
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
    Ok(())
}

fn len32(data: &[u8]) -> Result<u32, String> {
    u32::try_from(data.len()).map_err(|_| "an icon image over 4 GiB".to_owned())
}

/// `image` as an icon DIB: a BITMAPINFOHEADER of twice its height, the
/// straight-alpha BGRA rows bottom up, then the AND mask, one bit a pixel set
/// where it is transparent, its rows padded to 4 bytes.
pub fn dib(image: &RgbaImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let mask_row = width.div_ceil(32) as usize * 4;
    let colour_bytes = width * height * 4;
    let mask_bytes = (mask_row as u32) * height;
    let mut out = Vec::with_capacity((BITMAPINFOHEADER_SIZE + colour_bytes + mask_bytes) as usize);
    out.extend(BITMAPINFOHEADER_SIZE.to_le_bytes());
    // Icon sides are at most 256, far below i32::MAX.
    out.extend((width as i32).to_le_bytes());
    out.extend((height as i32 * 2).to_le_bytes());
    out.extend(1u16.to_le_bytes()); // planes
    out.extend(32u16.to_le_bytes()); // bits a pixel
    out.extend(0u32.to_le_bytes()); // BI_RGB
    out.extend((colour_bytes + mask_bytes).to_le_bytes());
    out.extend([0; 16]); // resolution and palette: none
    let rows = || (0..height).rev();
    for y in rows() {
        for x in 0..width {
            let Rgba([r, g, b, a]) = *image.get_pixel(x, y);
            out.extend([b, g, r, a]);
        }
    }
    for y in rows() {
        let mut row = vec![0u8; mask_row];
        for x in 0..width {
            if image.get_pixel(x, y).0[3] == 0 {
                row[x as usize / 8] |= 0x80 >> (x % 8);
            }
        }
        out.extend(row);
    }
    out
}
