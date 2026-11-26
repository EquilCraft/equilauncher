//! The tray on Windows and macOS: the system's own notification icon through
//! `tray-icon`. It is built on the main thread after the app started; its
//! handlers only send into the app's channel.
//!
//! There is no radio group in the native menus, so the account group is made
//! of check items and exactly one is checked: the account in use.

use futures::channel::mpsc::UnboundedSender;
use gpui::{App, Task};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{MenuText, Setup, TrayEvent, TrayItem, event_id, event_of_id};

/// The icon in the notification area.
pub struct Handle {
    icon: TrayIcon,
    text: MenuText,
}

impl Handle {
    /// Replaces the native menu with one built from `items`.
    pub fn set_menu(&self, items: Vec<TrayItem>) {
        match build_menu(&items, &self.text) {
            Ok(menu) => self.icon.set_menu(Some(Box::new(menu))),
            Err(error) => tracing::warn!("cannot rebuild the tray menu: {error}"),
        }
    }
}

/// `&` starts a mnemonic in native menus; `&&` is a literal one.
fn escape(label: &str) -> String {
    label.replace('&', "&&")
}

fn build_menu(items: &[TrayItem], text: &MenuText) -> Result<Menu, tray_icon::menu::Error> {
    let menu = Menu::new();
    for item in items {
        let id = event_id(item);
        match item {
            TrayItem::Header(label) | TrayItem::Game(label) => {
                menu.append(&MenuItem::new(escape(label), false, None))?;
            }
            TrayItem::AccountsHeader => {
                menu.append(&MenuItem::new(escape(&text.accounts), false, None))?;
            }
            TrayItem::Open => {
                let id = id.unwrap_or_default();
                menu.append(&MenuItem::with_id(id, escape(&text.open), true, None))?;
            }
            TrayItem::Quit { ask } => {
                let label = if *ask { &text.quit_ask } else { &text.quit };
                let id = id.unwrap_or_default();
                menu.append(&MenuItem::with_id(id, escape(label), true, None))?;
            }
            TrayItem::Account { label, current, .. } => {
                let id = id.unwrap_or_default();
                let row = CheckMenuItem::with_id(id, escape(label), true, *current, None);
                menu.append(&row)?;
            }
            TrayItem::Separator => menu.append(&PredefinedMenuItem::separator())?,
        }
    }
    Ok(menu)
}

fn send(events: &UnboundedSender<TrayEvent>, event: TrayEvent) {
    // A closed channel means the app is quitting.
    let _ = events.unbounded_send(event);
}

/// Builds the icon. It runs on the calling thread, which has to be the main
/// one.
pub fn start(_cx: &mut App, setup: Setup) -> Task<anyhow::Result<Handle>> {
    Task::ready(build(setup))
}

fn build(setup: Setup) -> anyhow::Result<Handle> {
    let Setup {
        name,
        icons,
        text,
        items,
        events,
    } = setup;
    // The largest picture; the system scales it to its notification area.
    let picture = icons
        .last()
        .ok_or_else(|| anyhow::anyhow!("there is no tray icon picture"))?;
    let icon = Icon::from_rgba(picture.rgba.clone(), picture.width, picture.height)
        .map_err(|error| anyhow::anyhow!("bad tray icon: {error}"))?;

    let menu_events = events.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if let Some(event) = event_of_id(&event.id.0) {
            send(&menu_events, event);
        }
    }));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            send(&events, TrayEvent::Open);
        }
    }));

    let menu = build_menu(&items, &text)
        .map_err(|error| anyhow::anyhow!("cannot build the tray menu: {error}"))?;
    let tray = TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip(&name)
        .with_menu(Box::new(menu))
        // A left click opens the launcher; the menu is the right click's.
        .with_menu_on_left_click(false)
        .build()
        .map_err(|error| anyhow::anyhow!("cannot create the tray icon: {error}"))?;
    Ok(Handle { icon: tray, text })
}

#[cfg(test)]
mod tests {
    use super::escape;

    #[test]
    fn an_ampersand_is_not_a_mnemonic() {
        assert_eq!(escape("A & B"), "A && B");
    }
}
