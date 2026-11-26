//! The tray on Linux and FreeBSD: a StatusNotifierItem over D-Bus (`ksni`),
//! run on the gpui_tokio runtime. Its callbacks only send into the app's
//! channel.

use std::sync::Arc;

use futures::StreamExt;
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
        // shows it and stops hiding. The service stays: the host comes back
        // when the shell restarts or the screen unlocks.
        send(&self.events, TrayEvent::Gone);
        true
    }

    fn watcher_online(&self) {
        send(&self.events, TrayEvent::Back);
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
            TrayItem::Separator => MenuItem::Separator,
            // Handled above.
            TrayItem::Account { .. } => MenuItem::Separator,
        });
    }
    flush_accounts(&mut out, &mut run, events);
    out
}

/// dbusmenu takes `_` as a mnemonic marker; `__` is a literal underscore.
fn escape(label: &str) -> String {
    label.replace('_', "__")
}

fn disabled(label: &str) -> MenuItem<KsniTray> {
    StandardItem {
        label: escape(label),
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
        label: escape(label),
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
                    label: escape(&row.label),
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
    /// Feeds the one task that applies the menus, so they reach the host in
    /// the order they were sent.
    menus: UnboundedSender<Vec<TrayItem>>,
}

impl Handle {
    /// Hands the new menu to the service, which tells the host.
    pub fn set_menu(&self, items: Vec<TrayItem>) {
        // A closed channel means the service stopped.
        let _ = self.menus.unbounded_send(items);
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
        let tray = Arc::new(handle);
        let (menus, mut queue) = futures::channel::mpsc::unbounded::<Vec<TrayItem>>();
        let service = Arc::clone(&tray);
        // Ends when the Handle is dropped and the queue closes.
        runtime.spawn(async move {
            while let Some(items) = queue.next().await {
                if service.update(|tray| tray.items = items).await.is_none() {
                    break;
                }
            }
        });
        Ok(Handle { tray, menus })
    })
}

#[cfg(test)]
mod tests {
    use ksni::Tray as _;

    use super::*;

    fn tray_with_events() -> (
        KsniTray,
        futures::channel::mpsc::UnboundedReceiver<TrayEvent>,
    ) {
        let (events, received) = futures::channel::mpsc::unbounded();
        let tray = KsniTray {
            name: "test".to_owned(),
            icons: Vec::new(),
            text: MenuText {
                games_header: String::new(),
                open: String::new(),
                accounts: String::new(),
                quit: String::new(),
                quit_ask: String::new(),
                playing: String::new(),
                needs_login: String::new(),
            },
            items: Vec::new(),
            events,
        };
        (tray, received)
    }

    #[test]
    fn a_host_that_goes_away_keeps_the_service_and_says_gone() {
        let (tray, mut received) = tray_with_events();
        assert!(tray.watcher_offline(OfflineReason::No));
        assert_eq!(received.try_recv().ok(), Some(TrayEvent::Gone));
    }

    #[test]
    fn a_host_that_is_back_says_back() {
        let (tray, mut received) = tray_with_events();
        tray.watcher_online();
        assert_eq!(received.try_recv().ok(), Some(TrayEvent::Back));
    }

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

    #[test]
    fn an_underscore_is_not_a_mnemonic() {
        assert_eq!(escape("Mr_Steve (playing)"), "Mr__Steve (playing)");
        assert_eq!(escape("Steve"), "Steve");
    }
}
