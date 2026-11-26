//! The demo build's backend URL and key pinning (J1, J3).
//!
//! The first start asks for the backend address; a successful `/meta` with a
//! `public_key` saves both to `<data>/demo.json`. Later starts compare the key
//! the backend reports with the pinned one, and stop on another.

mod pin;
mod view;

use equil_api::client::{ApiClient, ClientError};
use equil_api::wire::Meta;
use equil_core::config::CoreConfig;
use equil_format::contacts::Contacts;
use equil_format::sign::PublicKey;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, SharedString, Subscription, Task, Window,
};
use gpui_tokio::{JoinError, Tokio};
use url::Url;

use super::start::join_failed;
use super::start::view::{CardAction, ErrorCard, parts};
use crate::app::{LauncherModel, Route, StartError, StartErrorKind};
use crate::i18n::t;
use crate::text::input::{InputEvent, InputKind, TextInput};
use crate::text::selection::SelectionArea;
use pin::{
    DemoConfig, DemoFileError, KeyCheck, KeyProblem, check_key, demo_path, key_changed_details,
    parse_backend_url,
};

/// What the field starts with: where `serve --memory` listens by default.
const DEFAULT_URL: &str = "http://127.0.0.1:8080/";

/// What the demo setup needs between frames.
#[derive(Default)]
pub struct DemoState {
    area: Option<Entity<SelectionArea>>,
    input: Option<Entity<TextInput>>,
    _submit: Option<Subscription>,
    /// The one line under the form: why the connection did not happen.
    error: Option<SharedString>,
    /// A `/meta` check or the save is running.
    busy: bool,
    /// The field takes the focus when the form is next drawn.
    focus_pending: bool,
    task: Option<Task<()>>,
}

impl DemoState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }

    /// Makes the area and the field on first use and returns them.
    fn ensure(
        &mut self,
        cx: &mut Context<LauncherModel>,
    ) -> (Entity<SelectionArea>, Entity<TextInput>) {
        let area = self
            .area
            .get_or_insert_with(|| SelectionArea::new(cx))
            .clone();
        let input = match &self.input {
            Some(input) => input.clone(),
            None => {
                let input = cx.new(|cx| {
                    let mut input = TextInput::new(InputKind::Mono, cx);
                    input.set_text(DEFAULT_URL, cx);
                    input
                });
                self._submit = Some(cx.subscribe(&input, |model, _, event, cx| {
                    if *event == InputEvent::Submit {
                        model.demo_connect(cx);
                    }
                }));
                self.input = Some(input.clone());
                input
            }
        };
        (area, input)
    }
}

/// The URL card on [`Route::DemoSetup`].
pub fn render(model: &Entity<LauncherModel>, window: &mut Window, cx: &mut App) -> AnyElement {
    let (area, input) = model.update(cx, |model, cx| model.demo.ensure(cx));
    view::form(model, &area, &input, window, cx)
}

/// The card of a key that is not the pinned one (J3), drawn by the start
/// screen on [`Route::StartFailed`]: a message, the keys under "Details" and
/// "Закрыть".
pub(super) fn key_changed_card(error: &StartError, cx: &App) -> ErrorCard {
    let (icon, title, body) = parts(&StartErrorKind::KeyChanged);
    ErrorCard {
        icon,
        title: t(cx, title),
        body,
        // The message only (Q14): no admin to ask.
        contacts: Contacts::default(),
        details: error.details.clone().map(Into::into),
        action: CardAction::Close,
    }
}

/// The line under the form for a failed `/meta`.
pub fn form_error(error: &ClientError, cx: &App) -> SharedString {
    match error {
        ClientError::Network(_) => t(cx, "demo-url-no-connection"),
        // The backend's words, as they came.
        other => SharedString::from(other.to_string()),
    }
}

/// A failed start whose reason is only the text.
fn server_failure(details: String, contacts: Contacts) -> StartError {
    StartError {
        kind: StartErrorKind::Server,
        contacts,
        details: Some(details),
    }
}

impl LauncherModel {
    /// Begins the demo flow: ask for the backend URL, pin its key, connect.
    pub fn demo_start(&mut self, cx: &mut Context<Self>) {
        self.demo.ensure(cx);
        self.demo.error = None;
        self.finish_demo_form(cx);
        let path = demo_path(&self.layout);
        let read = cx.background_spawn(async move { pin::load(&path) });
        self.demo.task = Some(cx.spawn(async move |this, cx| {
            let loaded = read.await;
            this.update(cx, |model, cx| model.demo_loaded(loaded, cx))
                .ok();
        }));
    }

    fn demo_loaded(
        &mut self,
        loaded: Result<Option<DemoConfig>, DemoFileError>,
        cx: &mut Context<Self>,
    ) {
        match loaded {
            Ok(None) => {
                self.demo.focus_pending = true;
                self.set_route(Route::DemoSetup, cx);
            }
            Ok(Some(config)) => self.demo_check(config, cx),
            Err(error) => {
                // Showing J1 would pin a new key over an unreadable one.
                let error = server_failure(error.to_string(), self.last_contacts());
                self.set_route(Route::StartFailed(error), cx);
            }
        }
    }

    /// Asks `/meta` of the saved backend and compares its key with the pinned.
    fn demo_check(&mut self, config: DemoConfig, cx: &mut Context<Self>) {
        let api = match ApiClient::new(config.backend_url.clone()) {
            Ok(api) => api,
            Err(error) => {
                let error = StartError::from_client(&error, self.last_contacts());
                return self.set_route(Route::StartFailed(error), cx);
            }
        };
        let meta = Tokio::spawn(cx, async move { api.meta().await });
        self.demo.task = Some(cx.spawn(async move |this, cx| {
            let result = meta.await;
            this.update(cx, |model, cx| model.demo_checked(config, result, cx))
                .ok();
        }));
    }

    fn demo_checked(
        &mut self,
        config: DemoConfig,
        result: Result<Result<Meta, ClientError>, JoinError>,
        cx: &mut Context<Self>,
    ) {
        let contacts = self.last_contacts();
        let meta = match result {
            Ok(Ok(meta)) => meta,
            Ok(Err(error)) => {
                let error = StartError::from_client(&error, contacts);
                return self.set_route(Route::StartFailed(error), cx);
            }
            Err(error) => {
                return self.set_route(Route::StartFailed(join_failed(&error, contacts)), cx);
            }
        };
        let checked = check_key(Some(&config.public_key), meta.public_key.as_deref());
        match checked {
            Ok(KeyCheck::Pin(_) | KeyCheck::Trusted) => {
                self.connect_demo(config.backend_url, config.public_key, cx);
            }
            Ok(KeyCheck::Changed { pinned, reported }) => {
                let path = demo_path(&self.layout);
                let error = StartError {
                    kind: StartErrorKind::KeyChanged,
                    contacts: Contacts::default(),
                    details: Some(key_changed_details(&pinned, &reported, &path)),
                };
                self.set_route(Route::StartFailed(error), cx);
            }
            Err(problem) => {
                let error = server_failure(problem.to_string(), contacts);
                self.set_route(Route::StartFailed(error), cx);
            }
        }
    }

    /// Opens the core on the pinned backend and walks to the first screen.
    /// The splash takes the window first: `open_secrets` may block on the
    /// secret store's probe, and J1 must not stay up (or take a second Connect)
    /// meanwhile.
    fn connect_demo(&mut self, url: Url, key: PublicKey, cx: &mut Context<Self>) {
        self.finish_demo_form(cx);
        self.set_route(Route::Starting, cx);
        let config = CoreConfig::new(self.config.project_name.clone(), url, vec![key]);
        let task = self.open_secrets(config, cx, Self::connected);
        self.start.task = Some(task);
    }

    /// "Подключиться" on J1: checks the address, asks `/meta`, pins the key.
    pub fn demo_connect(&mut self, cx: &mut Context<Self>) {
        let (_, input) = self.demo.ensure(cx);
        if self.demo.busy {
            return;
        }
        let Ok(url) = parse_backend_url(input.read(cx).text()) else {
            self.demo.error = Some(t(cx, "demo-url-invalid"));
            cx.notify();
            return;
        };
        let api = match ApiClient::new(url.clone()) {
            Ok(api) => api,
            Err(error) => {
                self.demo.error = Some(form_error(&error, cx));
                cx.notify();
                return;
            }
        };
        self.demo.error = None;
        self.demo.busy = true;
        input.update(cx, |input, cx| input.set_disabled(true, cx));
        let meta = Tokio::spawn(cx, async move { api.meta().await });
        self.demo.task = Some(cx.spawn(async move |this, cx| {
            let result = meta.await;
            this.update(cx, |model, cx| model.demo_probed(url, result, cx))
                .ok();
        }));
        cx.notify();
    }

    fn demo_probed(
        &mut self,
        url: Url,
        result: Result<Result<Meta, ClientError>, JoinError>,
        cx: &mut Context<Self>,
    ) {
        let meta = match result {
            Ok(Ok(meta)) => meta,
            Ok(Err(error)) => {
                self.demo.error = Some(form_error(&error, cx));
                return self.finish_demo_form(cx);
            }
            Err(error) => {
                self.demo.error = Some(SharedString::from(error.to_string()));
                return self.finish_demo_form(cx);
            }
        };
        match check_key(None, meta.public_key.as_deref()) {
            Ok(KeyCheck::Pin(key)) => self.pin_demo(
                DemoConfig {
                    backend_url: url,
                    public_key: key,
                },
                cx,
            ),
            // Nothing is pinned yet, so there is nothing to compare.
            Ok(KeyCheck::Trusted | KeyCheck::Changed { .. }) => self.finish_demo_form(cx),
            Err(problem) => self.no_key(problem, cx),
        }
    }

    /// A backend without a usable key cannot be a demo backend.
    fn no_key(&mut self, problem: KeyProblem, cx: &mut Context<Self>) {
        self.finish_demo_form(cx);
        let error = server_failure(problem.to_string(), self.last_contacts());
        self.set_route(Route::StartFailed(error), cx);
    }

    /// Saves the backend and the key, then connects.
    fn pin_demo(&mut self, config: DemoConfig, cx: &mut Context<Self>) {
        let path = demo_path(&self.layout);
        let saved = {
            let config = config.clone();
            cx.background_spawn(async move { pin::save(&path, &config) })
        };
        self.demo.task = Some(cx.spawn(async move |this, cx| {
            let saved = saved.await;
            this.update(cx, |model, cx| match saved {
                Ok(()) => model.connect_demo(config.backend_url, config.public_key, cx),
                Err(error) => {
                    model.demo.error = Some(SharedString::from(error.to_string()));
                    model.finish_demo_form(cx);
                }
            })
            .ok();
        }));
    }

    /// The form takes input again.
    fn finish_demo_form(&mut self, cx: &mut Context<Self>) {
        self.demo.busy = false;
        if let Some(input) = self.demo.input.clone() {
            input.update(cx, |input, cx| input.set_disabled(false, cx));
        }
        cx.notify();
    }
}
