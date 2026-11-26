//! The tray on Linux and FreeBSD: a StatusNotifierItem over D-Bus (`ksni`),
//! run on the gpui_tokio runtime. Its callbacks only send into the app's
//! channel.

use std::sync::Arc;

use futures::channel::mpsc::UnboundedSender;
use gpui::{App, Task};
use gpui_tokio::Tokio;
use ksni::menu::{RadioGroup, RadioItem, StandardItem};
use ksni::{MenuItem, OfflineReason, TrayMethods};
use uuid::Uuid;

use super::{IconImage, MenuText, Setup, TrayEvent, TrayItem};

/// The icon on the bus. `ksni` keeps it and asks for the menu on every
/// change.
struct KsniTray {
    name: String,
    icons: Vec<ksni::Icon>,
    text: MenuText,
    items: Vec<TrayItem>,
    events: UnboundedSender<TrayEvent>,
}

impl ksni::Tray for KsniTray {
    fn id(&self) -> String {
        self.name.clone()
    }

    fn title(&self) -> String {
        self.name.clone()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icons.clone()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        send(&self.events, TrayEvent::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        menu_items(&self.items, &self.text, &self.events)
    }

    fn watcher_offline(&self, _reason: OfflineReason) -> bool {
        // Without a host the window must not stay hidden: tell the app, which
        // shows it and stops hiding.
        send(&self.events, TrayEvent::Gone);
        false
    }
}

fn send(events: &UnboundedSender<TrayEvent>, event: TrayEvent) {
    // A closed channel means the app is quitting.
    let _ = events.unbounded_send(event);
}

/// The StatusNotifierItem wants ARGB32 in network byte order.
fn pixmap(icon: &IconImage) -> ksni::Icon {
    let mut data = icon.rgba.clone();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: i32::try_from(icon.width).unwrap_or(i32::MAX),
        height: i32::try_from(icon.height).unwrap_or(i32::MAX),
        data,
    }
}

/// An account row of a run, waiting to become one radio group.
struct Row {
    uuid: Uuid,
    label: String,
    current: bool,
}

/// The items as `ksni` menu items: every run of accounts is one radio group,
/// whose dot marks the current account.
fn menu_items(
    items: &[TrayItem],
    text: &MenuText,
    events: &UnboundedSender<TrayEvent>,
) -> Vec<MenuItem<KsniTray>> {
    let mut out = Vec::new();
    let mut run = Vec::new();
    for item in items {
        if let TrayItem::Account {
            uuid,
            label,
            current,
        } = item
        {
            run.push(Row {
                uuid: *uuid,
                label: label.clone(),
                current: *current,
            });
            continue;
        }
        flush_accounts(&mut out, &mut run, events);
        out.push(match item {
            TrayItem::Header(label) | TrayItem::Game(label) => disabled(label),
            TrayItem::AccountsHeader => disabled(&text.accounts),
            TrayItem::Open => clickable(&text.open, TrayEvent::Open, events),
            TrayItem::Quit { ask } => {
                let label = if *ask { &text.quit_ask } else { &text.quit };
                clickable(label, TrayEvent::Quit, events)
            }
            // Handled above.
            TrayItem::Account { .. } | TrayItem::Separator => MenuItem::Separator,
        });
    }
    flush_accounts(&mut out, &mut run, events);
    out
}

fn disabled(label: &str) -> MenuItem<KsniTray> {
    StandardItem {
        label: label.to_owned(),
        enabled: false,
        ..Default::default()
    }
    .into()
}

fn clickable(
    label: &str,
    event: TrayEvent,
    events: &UnboundedSender<TrayEvent>,
) -> MenuItem<KsniTray> {
    let events = events.clone();
    StandardItem {
        label: label.to_owned(),
        activate: Box::new(move |_| send(&events, event)),
        ..Default::default()
    }
    .into()
}

fn flush_accounts(
    out: &mut Vec<MenuItem<KsniTray>>,
    run: &mut Vec<Row>,
    events: &UnboundedSender<TrayEvent>,
) {
    if run.is_empty() {
        return;
    }
    let rows = std::mem::take(run);
    // Out of range when no account is in use: no dot.
    let selected = rows
        .iter()
        .position(|row| row.current)
        .unwrap_or(usize::MAX);
    let uuids: Vec<Uuid> = rows.iter().map(|row| row.uuid).collect();
    let events = events.clone();
    out.push(
        RadioGroup {
            selected,
            select: Box::new(move |_, index| {
                if let Some(uuid) = uuids.get(index) {
                    send(&events, TrayEvent::Switch(*uuid));
                }
            }),
            options: rows
                .into_iter()
                .map(|row| RadioItem {
                    label: row.label,
                    ..Default::default()
                })
                .collect(),
        }
        .into(),
    );
}

/// The running icon.
pub struct Handle {
    tray: Arc<ksni::Handle<KsniTray>>,
    runtime: tokio::runtime::Handle,
}

impl Handle {
    /// Hands the new menu to the service, which tells the host.
    pub fn set_menu(&self, items: Vec<TrayItem>) {
        let tray = Arc::clone(&self.tray);
        self.runtime.spawn(async move {
            tray.update(|tray| tray.items = items).await;
        });
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // The shutdown runs on the runtime; nobody waits for it.
        drop(self.tray.shutdown());
    }
}

/// Registers the icon on the session bus. It fails when there is no bus or no
/// host to show the icon.
pub fn start(cx: &mut App, setup: Setup) -> Task<anyhow::Result<Handle>> {
    let Setup {
        name,
        icons,
        text,
        items,
        events,
    } = setup;
    let tray = KsniTray {
        name,
        icons: icons.iter().map(pixmap).collect(),
        text,
        items,
        events,
    };
    let runtime = Tokio::handle(cx);
    let started = Tokio::spawn(cx, async move { tray.spawn().await });
    cx.spawn(async move |_| {
        let handle = started
            .await
            .map_err(|error| anyhow::anyhow!("the tray service stopped: {error}"))?
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        Ok(Handle {
            tray: Arc::new(handle),
            runtime,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pixel_is_sent_as_argb() {
        let icon = IconImage {
            width: 1,
            height: 1,
            rgba: vec![1, 2, 3, 4],
        };
        let sent = pixmap(&icon);
        assert_eq!((sent.width, sent.height), (1, 1));
        assert_eq!(sent.data, [4, 1, 2, 3]);
    }
}
