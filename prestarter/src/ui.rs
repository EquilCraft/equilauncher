//! The windows of the prestarter: H1 (download progress) and H3 (failure
//! with Retry and Close).
//!
//! The flow runs on tokio and owns a [`UiHandle`]; the egui window runs on the
//! main thread and owns the matching [`UiLink`]. The window repaints only on
//! input or when the flow calls [`UiHandle::show`] or drops the handle: there
//! is no polling.

mod draw;
mod text;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui;
use tokio::sync::mpsc;

use crate::model::{Choice, Lang, Progress, Screen};

pub use draw::Look;
pub use text::{format_size, format_speed, percent, percent_text, progress_numbers};

/// The window could not be created or run.
#[derive(Debug, thiserror::Error)]
pub enum UiError {
    #[error("the window failed: {0}")]
    Window(String),
}

/// What the flow and the window share.
struct State {
    /// What the window shows; also what it shows first if `show` came before it.
    screen: Screen,
    /// Set when the window exists, to wake it.
    ctx: Option<egui::Context>,
    /// The flow dropped its handle: the window must close.
    closed: bool,
}

struct Shared {
    state: Mutex<State>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // The state is plain data and never left half-written, so a poisoned
        // lock is still usable.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Wakes the window, if there is one. Called with the lock released.
    fn wake(ctx: Option<egui::Context>) {
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
}

/// The flow's side. Dropping it closes the window.
pub struct UiHandle {
    shared: Arc<Shared>,
    choices: mpsc::UnboundedReceiver<Choice>,
}

/// The window's side.
pub struct UiLink {
    shared: Arc<Shared>,
    choices: mpsc::UnboundedSender<Choice>,
}

/// Creates the two ends. The initial screen is an empty progress bar.
pub fn channel() -> (UiHandle, UiLink) {
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            screen: Screen::Progress(Progress::default()),
            ctx: None,
            closed: false,
        }),
    });
    let (tx, rx) = mpsc::unbounded_channel();
    (
        UiHandle {
            shared: shared.clone(),
            choices: rx,
        },
        UiLink {
            shared,
            choices: tx,
        },
    )
}

impl UiHandle {
    /// Shows `screen` and wakes the window. A screen shown before the window
    /// exists is kept and drawn first.
    pub fn show(&self, screen: Screen) {
        let ctx = {
            let mut state = self.shared.lock();
            state.screen = screen;
            state.ctx.clone()
        };
        Shared::wake(ctx);
    }

    /// The player's next choice. `Choice::Close` once the window is gone.
    pub async fn choice(&mut self) -> Choice {
        self.choices.recv().await.unwrap_or(Choice::Close)
    }
}

impl Drop for UiHandle {
    fn drop(&mut self) {
        let ctx = {
            let mut state = self.shared.lock();
            state.closed = true;
            state.ctx.clone()
        };
        // The window only notices `closed` in a frame, so wake it.
        Shared::wake(ctx);
    }
}

impl UiLink {
    fn screen(&self) -> Screen {
        self.shared.lock().screen
    }

    fn closed(&self) -> bool {
        self.shared.lock().closed
    }

    /// Registers the window's context so that `show` and the handle's drop
    /// can wake it.
    fn attach(&self, ctx: egui::Context) {
        self.shared.lock().ctx = Some(ctx);
    }

    fn send(&self, choice: Choice) {
        // The flow may be gone already; then nobody needs the answer.
        let _ = self.choices.send(choice);
    }
}

/// Runs the window on the calling (main) thread until it closes.
///
/// Returns at once if the flow has already dropped its handle.
pub fn run_window(look: Look, lang: Lang, link: UiLink) -> Result<(), UiError> {
    if link.closed() {
        return Ok(());
    }
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(&look.name)
        .with_inner_size(draw::WINDOW_SIZE)
        .with_resizable(false)
        .with_maximize_button(false);
    if let Some(icon) = window_icon(look.icon_png) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..eframe::NativeOptions::default()
    };
    let title = look.name.clone();
    eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            let mut look = look;
            draw::install_fonts(&cc.egui_ctx, look.ui_font.as_ref());
            let mark = load_mark(&cc.egui_ctx, look.mark_png);
            look.mark = mark.as_ref().map(egui::TextureHandle::id);
            link.attach(cc.egui_ctx.clone());
            Ok(Box::new(App {
                look,
                _mark: mark,
                lang,
                link,
                sent_close: false,
            }))
        }),
    )
    .map_err(|e| UiError::Window(e.to_string()))
}

struct App {
    look: Look,
    /// Keeps the texture of `look.mark` alive.
    _mark: Option<egui::TextureHandle>,
    lang: Lang,
    link: UiLink,
    /// `Choice::Close` went out already.
    sent_close: bool,
}

impl App {
    fn close(&mut self, ctx: &egui::Context) {
        if !self.sent_close {
            self.sent_close = true;
            self.link.send(Choice::Close);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.link.closed() {
            // The flow is done: leave without telling it anything.
            self.sent_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // The system close button is the same as the "Close" button.
        if ctx.input(|i| i.viewport().close_requested()) {
            self.close(&ctx);
            return;
        }
        let drawn = draw::draw(ui, &self.look, self.lang, self.link.screen());
        match drawn.choice {
            Some(Choice::Close) => self.close(&ctx),
            Some(choice) => self.link.send(choice),
            None => {}
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        draw::background().to_normalized_gamma_f32()
    }
}

/// The window icon from the app icon `png`: the taskbar and Alt+Tab on
/// Windows, the Dock on macOS, the window on X11. A PNG that does not decode
/// keeps eframe's own icon, with a warning.
fn window_icon(png: Option<&[u8]>) -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(png?)
        .map_err(|error| tracing::warn!("cannot decode the app icon: {error}"))
        .ok()
}

/// The texture of the logo `png`. The window shows it smaller than the PNG,
/// so it has mipmaps, which keep its edges smooth. A PNG that does not decode
/// gives none, with a warning, and the window draws the "eq" tile.
fn load_mark(ctx: &egui::Context, png: Option<&[u8]>) -> Option<egui::TextureHandle> {
    let icon = eframe::icon_data::from_png_bytes(png?)
        .map_err(|error| tracing::warn!("cannot decode the logo: {error}"))
        .ok()?;
    // The decoder gives `width * height * 4` bytes, which fit in `usize`.
    let size = [icon.width as usize, icon.height as usize];
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
    let options = egui::TextureOptions {
        mipmap_mode: Some(egui::TextureFilter::Linear),
        ..egui::TextureOptions::LINEAR
    };
    Some(ctx.load_texture("mark", image, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Branding;
    use crate::model::Failure;
    use eframe::icon_data::IconDataExt;

    #[test]
    fn the_window_icon_is_the_decoded_png() {
        let icon = egui::IconData {
            rgba: [[1, 2, 3, 255], [4, 5, 6, 0]].concat(),
            width: 2,
            height: 1,
        };
        let png = icon.to_png_bytes().unwrap();
        assert_eq!(window_icon(Some(&png)), Some(icon));
        assert_eq!(window_icon(Some(b"not a png")), None);
        assert_eq!(window_icon(None), None);
    }

    #[test]
    fn the_mark_is_loaded_with_mipmaps_at_its_size() {
        let icon = egui::IconData {
            rgba: [[1, 2, 3, 255]; 6].concat(),
            width: 3,
            height: 2,
        };
        let png = icon.to_png_bytes().unwrap();
        let ctx = egui::Context::default();
        let mark = load_mark(&ctx, Some(&png)).unwrap();
        assert_eq!(mark.size(), [3, 2]);
        let options = ctx.tex_manager().read().meta(mark.id()).unwrap().options;
        assert!(options.mipmap_mode.is_some());
        assert!(load_mark(&ctx, Some(b"not a png")).is_none());
        assert!(load_mark(&ctx, None).is_none());
    }

    #[test]
    fn a_screen_shown_before_the_window_exists_is_kept() {
        let (handle, link) = channel();
        assert_eq!(link.screen(), Screen::Progress(Progress::default()));
        let failed = Screen::Failed(Failure::Damaged);
        handle.show(failed);
        assert_eq!(link.screen(), failed);
        let progress = Screen::Progress(Progress {
            done: 1,
            total: 2,
            bytes_per_sec: 3,
        });
        handle.show(progress);
        assert_eq!(link.screen(), progress);
    }

    #[test]
    fn show_wakes_the_window_and_so_does_dropping_the_handle() {
        let (handle, link) = channel();
        let ctx = egui::Context::default();
        link.attach(ctx.clone());
        let repaints = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = repaints.clone();
        ctx.set_request_repaint_callback(move |_| {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
        handle.show(Screen::Failed(Failure::Unavailable));
        assert_eq!(repaints.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert!(!link.closed());
        // egui reports one repaint request per pass, so end the pass first.
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .drop_without_applying_deltas();
        drop(handle);
        assert_eq!(repaints.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(link.closed());
    }

    #[test]
    fn a_dropped_handle_before_the_window_starts_ends_the_run() {
        let (handle, link) = channel();
        drop(handle);
        assert!(
            run_window(
                Look::new("EquilCraft", &Branding::default()),
                Lang::En,
                link
            )
            .is_ok()
        );
    }

    #[tokio::test]
    async fn choices_reach_the_flow_in_order() {
        let (mut handle, link) = channel();
        link.send(Choice::Retry);
        link.send(Choice::Close);
        assert_eq!(handle.choice().await, Choice::Retry);
        assert_eq!(handle.choice().await, Choice::Close);
    }

    #[tokio::test]
    async fn choice_is_close_once_the_window_is_gone() {
        let (mut handle, link) = channel();
        drop(link);
        assert_eq!(handle.choice().await, Choice::Close);
    }

    #[test]
    fn the_handle_is_send() {
        fn assert_send<T: Send>() {}
        assert_send::<UiHandle>();
    }
}
