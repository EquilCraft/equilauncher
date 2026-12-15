//! Account skins: fetched from the URL the backend gives, cached on disk and
//! cut down to the face for the account list.

use std::collections::HashMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use image::{ImageFormat, ImageReader, Limits, RgbaImage};
use tokio::sync::Mutex;
use url::Url;
use uuid::Uuid;

use crate::atomic::write_atomic;
use crate::data_dir::Layout;

/// A skin larger than this is not fetched.
const MAX_SKIN_BYTES: usize = 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// Skins are 64 px wide, HD ones a few times that.
const MAX_SKIN_SIDE: u32 = 4096;

#[derive(Debug, thiserror::Error)]
pub enum SkinError {
    #[error("cannot build the HTTP client: {0}")]
    Client(reqwest::Error),
    #[error("{path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("not a valid PNG image: {0}")]
    Decode(image::ImageError),
    #[error("cannot encode the head: {0}")]
    Encode(image::ImageError),
    #[error("a skin of {width}x{height} px has no head in it")]
    BadSize { width: u32, height: u32 },
    #[error("the head size must not be zero")]
    ZeroSize,
}

/// The skin cache of a data directory.
#[derive(Debug)]
pub struct Skins {
    dir: PathBuf,
    http: reqwest::Client,
    /// The last URL attempted, with downloads serialized per account.
    fetched: Mutex<HashMap<Uuid, Arc<Mutex<Option<Url>>>>>,
}

impl Skins {
    pub fn new(layout: &Layout) -> Result<Self, SkinError> {
        let dir = layout.root().join("skins");
        std::fs::create_dir_all(&dir).map_err(|source| SkinError::Io {
            path: dir.clone(),
            source,
        })?;
        let http = reqwest::Client::builder()
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("equilauncher/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(SkinError::Client)?;
        Ok(Self {
            dir,
            http,
            fetched: Mutex::new(HashMap::new()),
        })
    }

    fn png_path(&self, uuid: Uuid) -> PathBuf {
        self.dir.join(format!("{uuid}.png"))
    }

    fn url_path(&self, uuid: Uuid) -> PathBuf {
        self.dir.join(format!("{uuid}.url"))
    }

    /// The skin PNG of `uuid`. The first URL and any change are fetched and
    /// cached; if that fails the cached file is returned.
    /// Without `url` the account has no skin: the cache is removed.
    pub async fn skin(&self, uuid: Uuid, url: Option<&Url>) -> Option<Vec<u8>> {
        let request = {
            let mut fetched = self.fetched.lock().await;
            Arc::clone(fetched.entry(uuid).or_default())
        };
        let mut fetched = request.lock().await;
        let Some(url) = url else {
            *fetched = None;
            self.forget(uuid).await;
            return None;
        };
        if fetched.as_ref() != Some(url) {
            let result = self.fetch(url).await;
            *fetched = Some(url.clone());
            match result {
                Ok(bytes) => {
                    self.store(uuid, url, &bytes).await;
                    return Some(bytes);
                }
                Err(reason) => {
                    // The URL may carry a query; keep it out of the log.
                    tracing::warn!("cannot fetch the skin of {uuid}: {reason}");
                }
            }
        }
        tokio::fs::read(self.png_path(uuid)).await.ok()
    }

    async fn forget(&self, uuid: Uuid) {
        for path in [self.png_path(uuid), self.url_path(uuid)] {
            if let Err(e) = tokio::fs::remove_file(&path).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!("cannot remove {}: {e}", path.display());
            }
        }
    }

    async fn store(&self, uuid: Uuid, url: &Url, bytes: &[u8]) {
        let png = self.png_path(uuid);
        let url_file = self.url_path(uuid);
        let (bytes, url_text) = (bytes.to_vec(), url.to_string());
        // The disk work stays off the async threads.
        let written = tokio::task::spawn_blocking(move || {
            write_atomic(&png, &bytes, false)
                .and_then(|()| write_atomic(&url_file, url_text.as_bytes(), true))
        })
        .await
        .map_err(std::io::Error::other)
        .and_then(|result| result);
        if let Err(e) = written {
            tracing::warn!("cannot cache the skin of {uuid}: {e}");
        }
    }

    async fn fetch(&self, url: &Url) -> Result<Vec<u8>, String> {
        let mut response = self
            .http
            .get(url.clone())
            .send()
            .await
            .map_err(|e| e.without_url().to_string())?;
        if !response.status().is_success() {
            return Err(format!("status {}", response.status()));
        }
        if response
            .content_length()
            .is_some_and(|n| n > MAX_SKIN_BYTES as u64)
        {
            return Err("the skin is too large".into());
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| e.without_url().to_string())?
        {
            if body.len() + chunk.len() > MAX_SKIN_BYTES {
                return Err("the skin is too large".into());
            }
            body.extend_from_slice(&chunk);
        }
        decode(&body).map_err(|e| e.to_string())?;
        Ok(body)
    }
}

fn decode(png: &[u8]) -> Result<RgbaImage, SkinError> {
    let mut reader = ImageReader::with_format(Cursor::new(png), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SKIN_SIDE);
    limits.max_image_height = Some(MAX_SKIN_SIDE);
    reader.limits(limits);
    Ok(reader.decode().map_err(SkinError::Decode)?.into_rgba8())
}

/// The face of a skin with its hat layer over it, scaled to `size`×`size`
/// px (nearest neighbour) and encoded as PNG.
///
/// The skin is 64 px wide, or a multiple of that for HD skins; the old
/// 64×32 layout works too.
pub fn head_png(skin_png: &[u8], size: u32) -> Result<Vec<u8>, SkinError> {
    if size == 0 {
        return Err(SkinError::ZeroSize);
    }
    let skin = decode(skin_png)?;
    let (width, height) = skin.dimensions();
    let scale = width / 64;
    if scale == 0 || height < 16 * scale {
        return Err(SkinError::BadSize { width, height });
    }
    let side = 8 * scale;
    let mut out = RgbaImage::new(size, size);
    for y in 0..size {
        for x in 0..size {
            // Widened: `x * side` can pass u32 for a large `size`.
            let sx = u32::try_from(u64::from(x) * u64::from(side) / u64::from(size)).unwrap_or(0);
            let sy = u32::try_from(u64::from(y) * u64::from(side) / u64::from(size)).unwrap_or(0);
            let face = skin.get_pixel(8 * scale + sx, 8 * scale + sy).0;
            let hat = skin.get_pixel(40 * scale + sx, 8 * scale + sy).0;
            out.put_pixel(x, y, image::Rgba(over(hat, face)));
        }
    }
    let mut png = Vec::new();
    out.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
        .map_err(SkinError::Encode)?;
    Ok(png)
}

/// `top` over `bottom`, straight (non-premultiplied) RGBA.
fn over(top: [u8; 4], bottom: [u8; 4]) -> [u8; 4] {
    let ta = u32::from(top[3]);
    let ba = u32::from(bottom[3]);
    if ta == 255 {
        return top;
    }
    if ta == 0 {
        return bottom;
    }
    // Alphas in 0..=255; all sums stay far from overflow.
    let bottom_weight = ba * (255 - ta);
    let out_a = ta * 255 + bottom_weight; // scaled by 255
    if out_a == 0 {
        return [0; 4];
    }
    let mut px = [0u8; 4];
    for i in 0..3 {
        let c = (u32::from(top[i]) * ta * 255 + u32::from(bottom[i]) * bottom_weight + out_a / 2)
            / out_a;
        px[i] = u8::try_from(c.min(255)).unwrap_or(255);
    }
    px[3] = u8::try_from(((out_a + 127) / 255).min(255)).unwrap_or(255);
    px
}

#[cfg(test)]
mod tests {
    // Tests unwrap on purpose: a failure is the assertion.
    #![allow(clippy::unwrap_used)]

    use image::Rgba;

    use super::*;

    const FACE: [u8; 4] = [10, 20, 30, 255];
    const HAT: [u8; 4] = [200, 100, 50, 255];
    const CLEAR: [u8; 4] = [0, 0, 0, 0];

    fn encode(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    /// A skin `w`×`h` where the face is `FACE` and, per hat pixel (hx, hy) in
    /// 0..8, `hat(hx, hy)` is placed over the hat region.
    fn skin(w: u32, h: u32, hat: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let k = w / 64;
        let mut img = RgbaImage::from_pixel(w, h, Rgba([1, 2, 3, 255]));
        for y in 0..8 * k {
            for x in 0..8 * k {
                // A marker per face pixel, so the mapping is checkable.
                let face = [
                    FACE[0] + (x / k) as u8,
                    FACE[1] + (y / k) as u8,
                    FACE[2],
                    255,
                ];
                img.put_pixel(8 * k + x, 8 * k + y, Rgba(face));
                img.put_pixel(40 * k + x, 8 * k + y, Rgba(hat(x / k, y / k)));
            }
        }
        encode(&img)
    }

    fn head(png: &[u8], size: u32) -> RgbaImage {
        let bytes = head_png(png, size).unwrap();
        image::load_from_memory_with_format(&bytes, ImageFormat::Png)
            .unwrap()
            .into_rgba8()
    }

    fn face_px(x: u32, y: u32) -> [u8; 4] {
        [FACE[0] + x as u8, FACE[1] + y as u8, FACE[2], 255]
    }

    #[test]
    fn head_of_64x64_without_hat_is_the_face() {
        let h = head(&skin(64, 64, |_, _| CLEAR), 8);
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(h.get_pixel(x, y).0, face_px(x, y));
            }
        }
    }

    #[test]
    fn hat_covers_the_face_where_opaque() {
        let h = head(&skin(64, 64, |x, y| if x == y { HAT } else { CLEAR }), 8);
        for y in 0..8 {
            for x in 0..8 {
                let want = if x == y { HAT } else { face_px(x, y) };
                assert_eq!(h.get_pixel(x, y).0, want, "({x}, {y})");
            }
        }
    }

    #[test]
    fn a_translucent_hat_is_blended() {
        let half = [200, 100, 50, 128];
        let h = head(&skin(64, 64, |_, _| half), 8);
        // 0 + (200 * 128 + 10 * 127) / 255, rounded.
        let want = |t: u32, b: u32| ((t * 128 + b * 127 + 127) / 255) as u8;
        assert_eq!(
            h.get_pixel(0, 0).0,
            [want(200, 10), want(100, 20), want(50, 30), 255]
        );
    }

    #[test]
    fn old_64x32_skins_work() {
        let h = head(&skin(64, 32, |x, _| if x == 0 { HAT } else { CLEAR }), 8);
        assert_eq!(h.get_pixel(0, 3).0, HAT);
        assert_eq!(h.get_pixel(1, 3).0, face_px(1, 3));
    }

    #[test]
    fn hd_skins_scale_the_coordinates() {
        let h = head(
            &skin(128, 128, |x, y| if x == 7 && y == 0 { HAT } else { CLEAR }),
            8,
        );
        assert_eq!(h.get_pixel(7, 0).0, HAT);
        assert_eq!(h.get_pixel(6, 0).0, face_px(6, 0));
        assert_eq!(h.get_pixel(0, 7).0, face_px(0, 7));
        let h = head(&skin(256, 256, |_, _| CLEAR), 8);
        assert_eq!(h.get_pixel(5, 2).0, face_px(5, 2));
    }

    #[test]
    fn scaling_is_nearest_neighbour() {
        let png = skin(64, 64, |_, _| CLEAR);
        let up = head(&png, 32);
        assert_eq!(up.dimensions(), (32, 32));
        assert_eq!(up.get_pixel(0, 0).0, face_px(0, 0));
        assert_eq!(up.get_pixel(3, 3).0, face_px(0, 0));
        assert_eq!(up.get_pixel(4, 0).0, face_px(1, 0));
        assert_eq!(up.get_pixel(31, 31).0, face_px(7, 7));
        let down = head(&skin(128, 128, |_, _| CLEAR), 4);
        assert_eq!(down.get_pixel(0, 0).0, face_px(0, 0));
        assert_eq!(down.get_pixel(1, 0).0, face_px(2, 0));
        assert_eq!(down.get_pixel(3, 3).0, face_px(6, 6));
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(matches!(head_png(b"nope", 8), Err(SkinError::Decode(_))));
        let tiny = encode(&RgbaImage::new(16, 16));
        assert!(matches!(head_png(&tiny, 8), Err(SkinError::BadSize { .. })));
        let ok = skin(64, 64, |_, _| CLEAR);
        assert!(matches!(head_png(&ok, 0), Err(SkinError::ZeroSize)));
    }
}
