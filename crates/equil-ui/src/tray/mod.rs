//! The tray icon (§6.8): a pure menu model ([`menu`]) and one backend per
//! system, both sending what the player chose into one channel that the app
//! reads, so nothing polls.
//!
//! - Linux and FreeBSD: `ksni` (StatusNotifierItem), running on the tokio
//!   runtime.
//! - Windows and macOS: `tray-icon`, created on the main thread after the app
//!   started.

mod menu;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
mod ksni_tray;
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod native_tray;

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
use ksni_tray as backend;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use native_tray as backend;
/// No tray on other systems.
#[cfg(not(any(
    target_os = "linux",
    target_os = "freebsd",
    target_os = "windows",
    target_os = "macos"
)))]
mod backend {
    use gpui::{App, Task};

    use super::{Setup, TrayItem};

    pub struct Handle;

    impl Handle {
        pub fn set_menu(&self, _items: Vec<TrayItem>) {}
    }

    pub fn start(_cx: &mut App, _setup: Setup) -> Task<anyhow::Result<Handle>> {
        Task::ready(Err(anyhow::anyhow!("this system has no tray backend")))
    }
}

use std::sync::Arc;

use futures::channel::mpsc::UnboundedSender;
use gpui::{App, Image, Task};
use uuid::Uuid;

use crate::components::Branding;
use crate::images::{self, ImageCache, ImageKey};

pub use menu::{
    AccountLine, AccountState, GameLine, MenuInput, MenuText, TrayItem, account_label, menu,
};

/// The neutral "eq" tile of a build without its own tray icon, in two sizes.
const DEMO_ICON_32: &[u8] = include_bytes!("../../assets/tray/demo-32.png");
const DEMO_ICON_64: &[u8] = include_bytes!("../../assets/tray/demo-64.png");

/// What the player did in the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    /// "Открыть лаунчер", or a left click on the icon.
    Open,
    /// An account of the group.
    Switch(Uuid),
    Quit,
    /// The tray host went away: the icon is not shown any more. The service
    /// stays and registers again when a host is back.
    Gone,
    /// The tray host is back; the icon shows again.
    Back,
}

/// The id of a native menu item, which comes back with its click.
pub fn event_id(item: &TrayItem) -> Option<String> {
    match item {
        TrayItem::Open => Some(OPEN_ID.to_owned()),
        TrayItem::Quit { .. } => Some(QUIT_ID.to_owned()),
        TrayItem::Account { uuid, .. } => Some(format!("{ACCOUNT_PREFIX}{uuid}")),
        TrayItem::Header(_)
        | TrayItem::Game(_)
        | TrayItem::AccountsHeader
        | TrayItem::Separator => None,
    }
}

/// The event of a native menu item's id; `None` for an id that is not ours.
pub fn event_of_id(id: &str) -> Option<TrayEvent> {
    match id {
        OPEN_ID => Some(TrayEvent::Open),
        QUIT_ID => Some(TrayEvent::Quit),
        _ => id
            .strip_prefix(ACCOUNT_PREFIX)
            .and_then(|uuid| uuid.parse().ok())
            .map(TrayEvent::Switch),
    }
}

const OPEN_ID: &str = "open";
const QUIT_ID: &str = "quit";
const ACCOUNT_PREFIX: &str = "account:";

/// A decoded icon: 8-bit RGBA pixels, row by row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl IconImage {
    /// Decodes a PNG.
    pub fn from_png(bytes: &[u8]) -> Result<Self, image::ImageError> {
        let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)?;
        let rgba = decoded.into_rgba8();
        Ok(Self {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        })
    }
}

/// The pictures of the tray icon, built once through the image cache: the
/// project's own PNG, else the two sizes of the demo tile. A project PNG that
/// is not a PNG falls back to the demo tile, with a warning.
pub fn icon_pictures(branding: &Branding, cx: &mut App) -> Vec<Arc<Image>> {
    let cache = cx.default_global::<ImageCache>();
    if let Some(bytes) = &branding.tray_icon_png {
        let key = ImageKey::new("tray-icon", 0, 1);
        match cache.get_or_build(key, || images::png(bytes.to_vec())) {
            Ok(picture) => return vec![picture],
            Err(error) => tracing::warn!("the project's tray icon is not usable: {error}"),
        }
    }
    [(32, DEMO_ICON_32), (64, DEMO_ICON_64)]
        .into_iter()
        .filter_map(|(px, bytes)| {
            let key = ImageKey::new("tray-icon-demo", px, 1);
            cache
                .get_or_build(key, || images::png(bytes.to_vec()))
                .map_err(|error| tracing::warn!("the demo tray icon is not usable: {error}"))
                .ok()
        })
        .collect()
}

/// Decodes `pictures`, smallest first; one that does not decode is skipped.
pub fn decode_icons(pictures: &[Arc<Image>]) -> Vec<IconImage> {
    let mut icons: Vec<IconImage> = pictures
        .iter()
        .filter_map(|picture| {
            IconImage::from_png(&picture.bytes)
                .map_err(|error| tracing::warn!("cannot decode the tray icon: {error}"))
                .ok()
        })
        .collect();
    icons.sort_by_key(|icon| icon.width);
    icons
}

/// What a backend needs to put the icon up.
pub struct Setup {
    /// The application's name, the icon's id and title.
    pub name: String,
    /// At least one, smallest first.
    pub icons: Vec<IconImage>,
    pub text: MenuText,
    pub items: Vec<TrayItem>,
    pub events: UnboundedSender<TrayEvent>,
}

/// The icon on screen. Dropping it takes the icon away.
pub struct Tray {
    handle: backend::Handle,
}

impl Tray {
    /// Puts the icon up. The task fails when there is no tray to show it
    /// (no host, no bus); the caller treats the tray as absent then.
    pub fn start(cx: &mut App, setup: Setup) -> Task<anyhow::Result<Tray>> {
        if setup.icons.is_empty() {
            return Task::ready(Err(anyhow::anyhow!("there is no tray icon picture")));
        }
        let started = backend::start(cx, setup);
        // Not a background task: the native handle stays on the main thread.
        cx.spawn(async move |_| {
            Ok(Tray {
                handle: started.await?,
            })
        })
    }

    /// Replaces the menu.
    pub fn set_menu(&self, items: Vec<TrayItem>) {
        self.handle.set_menu(items);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_icons_decode_to_square_tiles() {
        for (bytes, side) in [(DEMO_ICON_32, 32), (DEMO_ICON_64, 64)] {
            let icon = IconImage::from_png(bytes).expect("a valid PNG");
            assert_eq!((icon.width, icon.height), (side, side));
            assert_eq!(icon.rgba.len(), (side * side * 4) as usize);
        }
    }

    #[test]
    fn menu_ids_round_trip_into_events() {
        let uuid = Uuid::from_u128(7);
        let account = TrayItem::Account {
            uuid,
            label: "Steve".to_owned(),
            current: true,
        };
        let cases = [
            (TrayItem::Open, TrayEvent::Open),
            (TrayItem::Quit { ask: true }, TrayEvent::Quit),
            (TrayItem::Quit { ask: false }, TrayEvent::Quit),
            (account, TrayEvent::Switch(uuid)),
        ];
        for (item, event) in cases {
            let id = event_id(&item).expect("an item that can be clicked");
            assert_eq!(event_of_id(&id), Some(event), "{item:?}");
        }
    }

    #[test]
    fn disabled_rows_and_foreign_ids_make_no_event() {
        assert_eq!(event_id(&TrayItem::Separator), None);
        assert_eq!(event_id(&TrayItem::AccountsHeader), None);
        assert_eq!(event_id(&TrayItem::Game("A: Steve".to_owned())), None);
        assert_eq!(event_of_id("account:not-a-uuid"), None);
        assert_eq!(event_of_id("something"), None);
    }
}
