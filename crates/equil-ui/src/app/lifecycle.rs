//! The life of the window and the process: closing, a second start showing
//! the window, and the data directory moving under a running launcher.

use equil_core::data_dir::Layout;
use equil_core::single_instance::Signal;
use gpui::{App, Context, Entity, Window};
use gpui_tokio::Tokio;

use super::model::{LauncherModel, Route};
use crate::frame::CloseHandler;

/// What the window's close buttons and Alt+F4 do: ask the model.
pub fn close_handler(model: &Entity<LauncherModel>) -> CloseHandler {
    let model = model.downgrade();
    std::rc::Rc::new(move |window, cx| {
        model
            .update(cx, |model, cx| model.request_close(window, cx))
            .ok();
    })
}

/// Shows the window when a second launcher asks for it.
pub(super) fn listen_single(model: &Entity<LauncherModel>, cx: &mut App) {
    let Some(primary) = &model.read(cx).config.single else {
        return;
    };
    let mut signals = match primary.listen(&Tokio::handle(cx)) {
        Ok(signals) => signals,
        Err(error) => {
            tracing::warn!("a second start cannot reach this launcher: {error}");
            return;
        }
    };
    let model = model.downgrade();
    cx.spawn(async move |cx| {
        while let Some(signal) = signals.recv().await {
            let Signal::Show = signal;
            if model.update(cx, |model, cx| model.show_window(cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

impl LauncherModel {
    /// The player closed the window. For now that quits; the tray replaces it.
    pub fn request_close(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.quit();
    }

    /// Brings the window to the front.
    pub fn show_window(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.window {
            window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
        }
    }

    /// The data directory is now `layout`: drops the core, reads the settings
    /// there and starts over.
    pub fn relocate(&mut self, layout: Layout, cx: &mut Context<Self>) {
        self.games_task = None;
        self.account_task = None;
        self.profiles_task = None;
        self.core = None;
        self.layout = layout;
        self.current = None;
        self.accounts.clear();
        self.profiles.clear();
        self.selected = None;
        self.games.clear();
        self.heads.retain_accounts(|_| false, cx);
        self.load_settings();
        self.overlay = None;
        self.route = Route::Starting;
        cx.notify();
        self.start(cx);
    }
}
