//! Skin heads: a letter tile until the skin has been fetched, cut and cached.

use std::collections::HashMap;
use std::sync::Arc;

use equil_core::skins::head_png;
use gpui::{Context, Image, ImageFormat, Window};
use gpui_tokio::Tokio;
use uuid::Uuid;

use super::model::LauncherModel;
use crate::components::HeadSource;

/// The state of one head: an account at one pixel size.
#[derive(Clone)]
enum Slot {
    Loading,
    /// The account has no usable skin; it keeps its letter.
    Missing,
    Ready(Arc<Image>),
}

/// The heads made so far, per account and physical size in pixels.
#[derive(Default)]
pub(super) struct HeadCache {
    slots: HashMap<(Uuid, u32), Slot>,
}

impl HeadCache {
    pub(super) fn clear(&mut self) {
        self.slots.clear();
    }
}

/// The side of a head in device pixels: `logical_px` at the window's scale
/// factor, at least 1.
pub fn physical_px(logical_px: u32, scale_factor: f32) -> u32 {
    let scaled = (logical_px as f32 * scale_factor).round();
    // The product of a small size and a sane scale; the cast saturates.
    (scaled as u32).max(1)
}

impl LauncherModel {
    /// The head of `uuid`, `logical_px` wide. The first call starts fetching
    /// the skin and answers with the account's letter; the screen repaints
    /// when the head is ready.
    pub fn head(
        &mut self,
        uuid: Uuid,
        logical_px: u32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> HeadSource {
        let px = physical_px(logical_px, window.scale_factor());
        let key = (uuid, px);
        match self.heads.slots.get(&key) {
            Some(Slot::Ready(image)) => return HeadSource::Image(Arc::clone(image)),
            Some(Slot::Loading | Slot::Missing) => return self.letter_head(uuid),
            None => {}
        }
        let account = self.accounts.iter().find(|row| row.info.uuid == uuid);
        let (Some(core), Some(account)) = (&self.core, account) else {
            return self.letter_head(uuid);
        };
        let skins = Arc::clone(&core.skins);
        let url = account.info.skin_url.clone();
        self.heads.slots.insert(key, Slot::Loading);
        let made = Tokio::spawn(cx, async move {
            let skin = skins.skin(uuid, url.as_ref()).await?;
            match head_png(&skin, px) {
                Ok(png) => Some(png),
                Err(error) => {
                    tracing::debug!("cannot cut the head of {uuid}: {error}");
                    None
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let png = made.await.ok().flatten();
            this.update(cx, |model, cx| {
                let slot = match png {
                    Some(png) => Slot::Ready(Arc::new(Image::from_bytes(ImageFormat::Png, png))),
                    None => Slot::Missing,
                };
                model.heads.slots.insert(key, slot);
                cx.notify();
            })
            .ok();
        })
        .detach();
        self.letter_head(uuid)
    }

    fn letter_head(&self, uuid: Uuid) -> HeadSource {
        let name = self
            .accounts
            .iter()
            .find(|row| row.info.uuid == uuid)
            .map_or("", |row| row.info.username.as_str());
        HeadSource::from_name(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_size_follows_the_scale_factor() {
        assert_eq!(physical_px(16, 1.0), 16);
        assert_eq!(physical_px(20, 1.5), 30);
        assert_eq!(physical_px(24, 2.0), 48);
        assert_eq!(physical_px(24, 1.25), 30);
    }

    #[test]
    fn a_head_is_never_zero_pixels() {
        assert_eq!(physical_px(0, 2.0), 1);
        assert_eq!(physical_px(1, 0.1), 1);
    }
}
