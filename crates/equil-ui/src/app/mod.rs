//! The launcher shell: one [`LauncherModel`] holds all state, [`Root`] draws
//! it, and the screens in `crate::screens` plug into both.
//!
//! The window is closed and re-created without losing anything: the model
//! outlives it. Core calls run on the tokio runtime through
//! `gpui_tokio::Tokio::spawn` and come back through `cx.spawn`.

mod heads;
mod lifecycle;
mod login_layout;
mod model;
mod root;
mod session;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Context as _;
use equil_core::config::CoreConfig;
use equil_core::game_log::GameLog;
use equil_core::prestarter::PrestarterWatch;
use equil_core::single_instance;
use gpui::{App, AppContext as _, QuitMode, WindowHandle};

use crate::assets::{Assets, load_fonts};
use crate::components::Branding;
use crate::i18n::{self, Lang};
use crate::plugin::Plugin;
use crate::text::{input, selection};
use crate::theme::{self, Theme};

pub use heads::physical_px;
pub use lifecycle::close_handler;
pub use login_layout::{brand_name, login_layout, splash_layout};
pub use model::{
    AccountRow, CopySource, Core, Dialog, DialogSpec, LauncherModel, LoginReason, ModelAction,
    Notice, Overlay, Route, SelectTarget, StartError, StartErrorKind, select_target,
};
pub use root::{Root, window_title};
pub use session::choose_selection;
pub(crate) use session::joined;

/// Everything a build fixes before the launcher starts.
pub struct AppConfig {
    /// Names the default data directory and the window's application id.
    pub project_name: String,
    pub mode: Mode,
    pub branding: Branding,
    pub language: Lang,
    /// The RAM slider's upper bound is at most this many MiB.
    pub ram_cap_mib: u32,
    /// The upper bound is at most this share of physical RAM.
    pub ram_share_percent: u32,
    /// The default of the "hide to tray" setting.
    pub hide_to_tray_default: bool,
    /// This run's own log, shown and copied with error dialogs.
    pub run_log: GameLog,
    /// The local UTC offset, read before any thread started.
    pub utc_offset_secs: i32,
    /// What follows the prestarter: Play waits for its check. `None` means
    /// there is no prestarter, so Play is never held back.
    pub prestarter: Option<PrestarterWatch>,
    /// The claim of this data directory; held for the life of the launcher.
    pub single: Option<single_instance::Primary>,
    /// The compiled-in plugins, in the order their hooks run.
    pub plugins: Vec<Arc<dyn Plugin>>,
}

/// What the launcher talks to.
pub enum Mode {
    /// A project build: the backend and keys are compiled in.
    Project(CoreConfig),
    /// The demo build: the player types the backend URL and the key is pinned
    /// on first use.
    Demo,
}

/// Runs the launcher until it quits.
///
/// The tokio runtime (2 workers) lives here and outlives the app. A model
/// that cannot be built (the data directory is not usable) ends the run with
/// its error.
pub fn run(config: AppConfig) -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .context("cannot start the tokio runtime")?;
    let handle = runtime.handle().clone();
    let config = Rc::new(config);
    let failure = Rc::new(RefCell::new(None));

    // The launcher quits only when told to: with no window it lives in the tray.
    let app = gpui_platform::application()
        .with_assets(Assets)
        .with_quit_mode(QuitMode::Explicit);
    app.run({
        let failure = Rc::clone(&failure);
        move |cx| {
            gpui_tokio::init_from_handle(cx, handle);
            if let Err(error) = start_app(&config, cx) {
                *failure.borrow_mut() = Some(error);
                cx.quit();
            }
        }
    });
    drop(runtime);
    match failure.take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Everything that needs the running app: fonts, theme, strings, keys, the
/// model, the window and the first step of the connection.
fn start_app(config: &Rc<AppConfig>, cx: &mut App) -> anyhow::Result<()> {
    theme::set_families(&config.branding.fonts);
    if let Err(error) = load_fonts(cx, &config.branding.fonts) {
        // The text system falls back to a system font.
        tracing::warn!("cannot register the fonts: {error}");
    }
    cx.set_global(config.branding.gold.map_or_else(Theme::default, Theme::new));
    i18n::init(cx, config.language);
    selection::bind_keys(cx);
    input::bind_keys(cx);

    let model = LauncherModel::create(Rc::clone(config), cx)?;
    open_main_window(&model, cx)?;
    lifecycle::keep_alive(&model, cx);
    lifecycle::listen_single(&model, cx);
    lifecycle::start_tray(&model, cx);
    model.update(cx, |model, cx| {
        for plugin in &config.plugins {
            plugin.start(model, cx);
        }
        model.start(cx);
    });
    Ok(())
}

/// Opens the main window on `model` and records it there.
pub fn open_main_window(
    model: &gpui::Entity<LauncherModel>,
    cx: &mut App,
) -> anyhow::Result<WindowHandle<Root>> {
    let (title, app_id) = {
        let model = model.read(cx);
        (
            root::window_title_of(model),
            model.config.project_name.clone(),
        )
    };
    let options = crate::frame::window_options(title, app_id, cx);
    let handle = cx.open_window(options, {
        let model = model.clone();
        move |window, cx| {
            crate::frame::install_close_handler(window, cx, close_handler(&model));
            cx.new(|cx| Root::new(model, window, cx))
        }
    })?;
    model.update(cx, |model, _| model.window = Some(handle));
    Ok(handle)
}
