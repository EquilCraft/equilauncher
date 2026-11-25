//! Every picture is built once into an `Arc<gpui::Image>` and kept by key; a
//! render only clones the `Arc`. Nothing here decodes pixels: GPUI decodes an
//! image on first paint and keeps it by the image's id, which a kept `Arc`
//! never changes.

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use gpui::{Global, Image, ImageFormat, SharedString};

/// The first bytes of every PNG file.
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// A picture could not be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageError {
    Empty,
    NotPng,
    /// The caller's own reason (a skin that could not be cut).
    Failed(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::Empty => f.write_str("the image has no bytes"),
            ImageError::NotPng => f.write_str("the image is not a PNG"),
            ImageError::Failed(why) => write!(f, "cannot build the image: {why}"),
        }
    }
}

impl std::error::Error for ImageError {}

/// An image built from PNG `bytes`.
pub fn png(bytes: Vec<u8>) -> Result<Arc<Image>, ImageError> {
    if bytes.is_empty() {
        return Err(ImageError::Empty);
    }
    if !bytes.starts_with(&PNG_SIGNATURE) {
        return Err(ImageError::NotPng);
    }
    Ok(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
}

/// An image built from SVG `bytes`.
pub fn svg(bytes: Vec<u8>) -> Result<Arc<Image>, ImageError> {
    if bytes.is_empty() {
        return Err(ImageError::Empty);
    }
    Ok(Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
}

/// What a picture is: a name, the side in device pixels and the pixel scale.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ImageKey {
    pub id: SharedString,
    pub px: u32,
    pub scale: u32,
}

impl ImageKey {
    pub fn new(id: impl Into<SharedString>, px: u32, scale: u32) -> Self {
        Self {
            id: id.into(),
            px,
            scale,
        }
    }
}

/// The built pictures. Install nothing: `cx.default_global::<ImageCache>()`
/// makes it on first use.
#[derive(Default)]
pub struct ImageCache {
    images: HashMap<ImageKey, Arc<Image>>,
}

impl Global for ImageCache {}

impl ImageCache {
    /// The picture of `key`, if it was built.
    pub fn get(&self, key: &ImageKey) -> Option<Arc<Image>> {
        self.images.get(key).cloned()
    }

    /// The picture of `key`; `build` runs only when there is none. A failed
    /// build is not kept, so the next call tries again.
    pub fn get_or_build(
        &mut self,
        key: ImageKey,
        build: impl FnOnce() -> Result<Arc<Image>, ImageError>,
    ) -> Result<Arc<Image>, ImageError> {
        if let Some(image) = self.images.get(&key) {
            return Ok(Arc::clone(image));
        }
        let image = build()?;
        self.images.insert(key, Arc::clone(&image));
        Ok(image)
    }

    /// Drops every size and scale of `id`.
    pub fn remove_id(&mut self, id: &str) {
        self.images.retain(|key, _| key.id != id);
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.images.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic() -> Result<Arc<Image>, ImageError> {
        png([PNG_SIGNATURE.as_slice(), b"data"].concat())
    }

    #[test]
    fn two_lookups_of_one_key_share_the_image() {
        let mut cache = ImageCache::default();
        let a = cache.get_or_build(ImageKey::new("a", 16, 1), pic).unwrap();
        let b = cache
            .get_or_build(ImageKey::new("a", 16, 1), || panic!("built twice"))
            .unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(Arc::ptr_eq(
            &a,
            &cache.get(&ImageKey::new("a", 16, 1)).unwrap()
        ));
    }

    #[test]
    fn another_scale_is_another_entry() {
        let mut cache = ImageCache::default();
        let a = cache.get_or_build(ImageKey::new("a", 16, 1), pic).unwrap();
        let b = cache.get_or_build(ImageKey::new("a", 16, 2), pic).unwrap();
        let c = cache.get_or_build(ImageKey::new("a", 32, 1), pic).unwrap();
        assert!(!Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(cache.len(), 3);
    }

    #[test]
    fn a_failed_build_is_not_kept() {
        let mut cache = ImageCache::default();
        let key = ImageKey::new("a", 16, 1);
        let failed = cache.get_or_build(key.clone(), || Err(ImageError::Failed("x".into())));
        assert_eq!(failed.unwrap_err(), ImageError::Failed("x".into()));
        assert!(cache.get(&key).is_none());
        assert!(cache.get_or_build(key, pic).is_ok());
    }

    #[test]
    fn remove_id_drops_every_scale_of_that_id_only() {
        let mut cache = ImageCache::default();
        for scale in [1, 2] {
            cache
                .get_or_build(ImageKey::new("a", 16, scale), pic)
                .unwrap();
        }
        cache.get_or_build(ImageKey::new("b", 16, 1), pic).unwrap();
        cache.remove_id("a");
        assert!(cache.get(&ImageKey::new("a", 16, 1)).is_none());
        assert!(cache.get(&ImageKey::new("a", 16, 2)).is_none());
        assert!(cache.get(&ImageKey::new("b", 16, 1)).is_some());
    }

    #[test]
    fn bytes_that_are_not_a_png_are_refused() {
        assert_eq!(png(Vec::new()).unwrap_err(), ImageError::Empty);
        assert_eq!(png(b"GIF89a....".to_vec()).unwrap_err(), ImageError::NotPng);
        assert_eq!(svg(Vec::new()).unwrap_err(), ImageError::Empty);
        assert!(svg(b"<svg/>".to_vec()).is_ok());
    }
}
