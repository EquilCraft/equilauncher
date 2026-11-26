//! The login flow on the model: starting it, answering the steps, polling an
//! external step and finishing with an account.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use equil_api::wire::{Step, StepKind};
use equil_core::accounts::{AccountsError, ActiveAccount, LoginProgress};
use gpui::{AppContext as _, Context, SharedString};
use gpui_tokio::Tokio;

use super::rules::{
    Failure, card_after_use_failure, card_locks, clears_after_refusal, field_values, focus_target,
    is_still_waiting, poll_interval,
};
use super::{FieldInput, Host, LoginState};
use crate::app::{LauncherModel, Overlay, Route, StartError, joined};
use crate::components::NoteKind;
use crate::i18n::{t, t_args};
use crate::text::input::{InputEvent, InputKind, TextInput};
use crate::text::selection::SelectionArea;

/// A call of the flow.
enum Call {
    Start,
    Submit(BTreeMap<String, String>),
    Poll,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Start,
    Submit,
    Poll,
}

impl Call {
    fn kind(&self) -> Kind {
        match self {
            Self::Start => Kind::Start,
            Self::Submit(_) => Kind::Submit,
            Self::Poll => Kind::Poll,
        }
    }
}

impl LauncherModel {
    /// Whether the screen of `host` is on top.
    fn login_visible(&self, host: Host) -> bool {
        match host {
            Host::Route(reason) => self.route == Route::Login(reason),
            Host::Modal => self.route.shows_main() && self.overlay == Some(Overlay::AddAccount),
        }
    }

    /// Starts a flow for `host`: the first call goes out at once.
    pub(super) fn login_begin(&mut self, host: Host, cx: &mut Context<Self>) {
        self.login_clear();
        self.login.host = Some(host);
        if self.login.watch.is_none() {
            let me = cx.entity();
            self.login.watch = Some(cx.observe(&me, |model, _, cx| model.login_sync(cx)));
        }
        self.login.area = Some(SelectionArea::new(cx));
        if let Some(core) = &self.core {
            self.login.flow = Some(Arc::new(tokio::sync::Mutex::new(
                core.accounts.begin_login(),
            )));
            self.login.busy = true;
            self.login_call(Call::Start, cx);
        }
        cx.notify();
    }

    /// Forgets the flow; answers of it that are still on the way are ignored.
    fn login_clear(&mut self) {
        let generation = self.login.generation + 1;
        let watch = self.login.watch.take();
        self.login = LoginState {
            generation,
            watch,
            ..LoginState::default()
        };
    }

    /// Ends the flow when its screen was left, whichever way.
    fn login_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.login.host
            && !self.login_visible(host)
        {
            self.login_clear();
            cx.notify();
        }
    }

    /// "Начать заново".
    pub fn login_restart(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.login.host {
            self.login_begin(host, cx);
        }
    }

    /// Answers the step on screen with what was typed.
    pub fn login_submit(&mut self, cx: &mut Context<Self>) {
        let is_form = self
            .login
            .step
            .as_ref()
            .is_some_and(|step| step.kind == StepKind::Form);
        if self.login.busy || self.login.ended || !is_form {
            return;
        }
        let texts: Vec<(String, String)> = self
            .login
            .inputs
            .iter()
            .map(|field| (field.id.clone(), field.input.read(cx).text().to_owned()))
            .collect();
        let values = field_values(texts.iter().map(|(id, text)| (id.as_str(), text.as_str())));
        self.login.busy = true;
        self.login.message = None;
        self.lock_inputs(true, cx);
        self.login_call(Call::Submit(values), cx);
        cx.notify();
    }

    /// Opens the page of an external step again.
    pub fn login_reopen(&mut self) {
        let url = self.login.step.as_ref().and_then(|step| step.url.as_ref());
        if let Some(url) = url {
            open_in_browser(url);
        }
    }

    /// Locks the inputs as the card's state says: busy or ended.
    fn sync_input_locks(&self, cx: &mut Context<Self>) {
        let locks = card_locks(self.login.busy, self.login.ended);
        self.lock_inputs(locks.inputs_locked, cx);
    }

    fn lock_inputs(&self, locked: bool, cx: &mut Context<Self>) {
        for field in &self.login.inputs {
            field
                .input
                .update(cx, |input, cx| input.set_disabled(locked, cx));
        }
    }

    /// Sends `call` through the flow on the tokio runtime. The answer is
    /// delivered whatever happens to the screen meanwhile: a request is never
    /// cut short, because it may be the one that stores the account.
    fn login_call(&mut self, call: Call, cx: &mut Context<Self>) {
        let Some(flow) = self.login.flow.clone() else {
            return;
        };
        let (generation, kind) = (self.login.generation, call.kind());
        let task = Tokio::spawn(cx, async move {
            let mut flow = flow.lock().await;
            match call {
                Call::Start => flow.start().await,
                Call::Submit(values) => flow.submit(values).await,
                Call::Poll => flow.poll().await,
            }
        });
        cx.spawn(async move |this, cx| {
            let result = joined(task.await);
            this.update(cx, |model, cx| {
                model.login_progress(generation, kind, result, cx);
            })
            .ok();
        })
        .detach();
    }

    fn login_progress(
        &mut self,
        generation: u64,
        kind: Kind,
        result: Result<LoginProgress, AccountsError>,
        cx: &mut Context<Self>,
    ) {
        let live = generation == self.login.generation
            && self.login.host.is_some_and(|host| self.login_visible(host));
        if !live {
            if matches!(result, Ok(LoginProgress::Done(_))) {
                // The account is stored, though nobody waits for it.
                self.reload_accounts(cx);
            }
            return;
        }
        if kind == Kind::Poll {
            self.login.polling = false;
        }
        match result {
            Ok(LoginProgress::Step(step)) => {
                if kind == Kind::Poll && is_still_waiting(self.login.step.as_ref(), &step) {
                    self.login.message = None;
                } else {
                    self.login_show(*step, cx);
                }
            }
            Ok(LoginProgress::Done(account)) => self.login_done(account, cx),
            Err(error) => self.login_failed(kind, &error, cx),
        }
        cx.notify();
    }

    /// Puts `step` on screen with an input per field.
    fn login_show(&mut self, step: Step, cx: &mut Context<Self>) {
        self.login.poll_task = None;
        self.login.polling = false;
        self.login.busy = false;
        self.login.message = None;
        self.login.step_number += 1;
        self.login.input_events.clear();
        self.login.inputs = step
            .fields
            .iter()
            .map(|field| {
                let kind = match field.kind {
                    equil_api::wire::FieldKind::Text => InputKind::Text,
                    equil_api::wire::FieldKind::Password => InputKind::Password,
                    equil_api::wire::FieldKind::Code => InputKind::Code,
                };
                let input = cx.new(|cx| TextInput::new(kind, cx));
                let events = cx.subscribe(&input, |model, _, event: &InputEvent, cx| {
                    if *event == InputEvent::Submit {
                        model.login_submit(cx);
                    }
                });
                self.login.input_events.push(events);
                FieldInput {
                    id: field.id.clone(),
                    kind: field.kind,
                    label: SharedString::from(field.label.clone()),
                    input,
                }
            })
            .collect();
        self.login.focus = (!self.login.inputs.is_empty()).then_some(0);
        if step.kind == StepKind::External {
            if let Some(url) = &step.url {
                open_in_browser(url);
            }
            self.login_poll_every(poll_interval(step.poll_interval), cx);
        }
        self.login.step = Some(step);
    }

    /// Polls the external step on a timer until the step is left.
    fn login_poll_every(&mut self, interval: std::time::Duration, cx: &mut Context<Self>) {
        let generation = self.login.generation;
        self.login.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let go_on = this.update(cx, |model, cx| model.login_poll(generation, cx));
                if !matches!(go_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// One tick of the timer; `false` once nothing is left to poll.
    fn login_poll(&mut self, generation: u64, cx: &mut Context<Self>) -> bool {
        let live = generation == self.login.generation
            && !self.login.ended
            && self.login.host.is_some_and(|host| self.login_visible(host));
        if !live {
            return false;
        }
        if !self.login.polling && !self.login.busy {
            self.login.polling = true;
            self.login_call(Call::Poll, cx);
        }
        true
    }

    /// The flow is done: the account is saved. Close the modal, then use it.
    fn login_done(&mut self, account: ActiveAccount, cx: &mut Context<Self>) {
        self.login.poll_task = None;
        // The card stays, locked, until the main screen replaces it.
        self.login.busy = true;
        self.lock_inputs(true, cx);
        self.reload_accounts(cx);
        if self.login.host == Some(Host::Modal) {
            self.set_overlay(None, cx);
        }
        let config = Rc::clone(&self.config);
        for plugin in &config.plugins {
            plugin.login(&account, self, cx);
        }
        self.use_account(account, cx);
    }

    /// The servers of the account that just signed in could not be read. On
    /// the login card the card is freed and tells why, so it never stays busy.
    pub(crate) fn login_use_failed(&mut self, error: &AccountsError, cx: &mut Context<Self>) {
        let visible = self.login.host.is_some_and(|host| self.login_visible(host));
        let Some(card) = card_after_use_failure(self.login.host, visible) else {
            return;
        };
        self.login.busy = card.busy;
        self.login.ended = card.ended;
        self.sync_input_locks(cx);
        self.login.message = Some(failure_text(&Failure::of(error), cx));
        cx.notify();
    }

    fn login_failed(&mut self, kind: Kind, error: &AccountsError, cx: &mut Context<Self>) {
        let failure = Failure::of(error);
        let text = failure_text(&failure, cx);
        match kind {
            Kind::Start => {
                // There is no step to stay on.
                let host = self.login.host;
                self.login_clear();
                if host == Some(Host::Modal) {
                    self.set_overlay(None, cx);
                    self.push_notice(NoteKind::Error, text, None, cx);
                } else {
                    let start = StartError::from_accounts(error, self.last_contacts());
                    self.set_route(Route::StartFailed(start), cx);
                }
            }
            Kind::Submit => {
                self.login.busy = false;
                if failure.clears_secrets() {
                    for field in &self.login.inputs {
                        if clears_after_refusal(field.kind) {
                            field.input.update(cx, |input, cx| input.clear(cx));
                        }
                    }
                }
                let kinds: Vec<_> = self.login.inputs.iter().map(|f| f.kind).collect();
                self.login.ended = failure.ends_flow(false);
                // An ended flow takes no more answers, so nothing is focused.
                self.login.focus = (!kinds.is_empty() && !self.login.ended)
                    .then(|| focus_target(&kinds, failure.clears_secrets()));
                self.sync_input_locks(cx);
                self.login.message = Some(text);
            }
            Kind::Poll => {
                if failure.ends_flow(true) {
                    self.login.poll_task = None;
                    self.login.ended = true;
                    self.sync_input_locks(cx);
                }
                self.login.message = Some(text);
            }
        }
    }
}

/// What the player reads for a failure.
fn failure_text(failure: &Failure, cx: &gpui::App) -> SharedString {
    match failure {
        Failure::Backend(message) => SharedString::from(message.clone()),
        Failure::TooManyAccounts(max) => {
            let max = i64::try_from(*max).unwrap_or(i64::MAX);
            t_args(cx, "login-too-many", &[("max", max.into())])
        }
        Failure::NoConnection => t(cx, "login-no-connection"),
        Failure::Server => t(cx, "login-server-error"),
        Failure::Local(details) => {
            t_args(cx, "login-failed", &[("details", details.as_str().into())])
        }
    }
}

/// Opens `url` in the browser. The URL is not logged: it may carry a state.
fn open_in_browser(url: &url::Url) {
    if let Err(error) = open::that_detached(url.as_str()) {
        tracing::warn!("cannot open the browser: {error}");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Arc;
    use std::time::Duration;

    use equil_api::client::ApiClient;
    use equil_core::accounts::{Accounts, MemoryStore};
    use equil_publisher::serve::{ServeOptions, spawn};

    use super::*;
    use crate::app::test_support::{self, Recorder, lines};

    /// Signs "Steve" in through `serve --memory`'s form step, on a MemoryStore.
    /// The runtime keeps the backend alive until it is dropped.
    fn steve(runtime: &tokio::runtime::Runtime) -> ActiveAccount {
        let storage = tempfile::tempdir().unwrap();
        let data = tempfile::tempdir().unwrap();
        runtime.block_on(async {
            let server = spawn(ServeOptions {
                storage_dir: storage.path().to_owned(),
                bind: "127.0.0.1:0".parse().unwrap(),
                extra_step: None,
                access_ttl: Duration::from_secs(900),
                session_ttl: Duration::from_secs(300),
                testers: BTreeSet::new(),
                ref_key_ttl: Duration::from_secs(300),
            })
            .await
            .unwrap();
            let api = ApiClient::new(server.base_url.clone()).unwrap();
            let accounts =
                Accounts::new(api, data.path().to_owned(), Arc::new(MemoryStore::new()), 3);
            let mut flow = accounts.begin_login();
            let LoginProgress::Step(step) = flow.start().await.unwrap() else {
                panic!("the first call must return a step");
            };
            assert_eq!(step.kind, StepKind::Form);
            let values: BTreeMap<String, String> = [("username", "Steve"), ("password", "pw")]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            match flow.submit(values).await.unwrap() {
                LoginProgress::Done(account) => account,
                LoginProgress::Step(step) => panic!("unexpected step {step:?}"),
            }
        })
    }

    #[gpui::test]
    fn login_done_runs_the_login_hooks_in_order_once_per_login(cx: &mut gpui::TestAppContext) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let account = steve(&runtime);
        let uuid = account.info().uuid;
        let (plugins, log) = Recorder::plugins(&["first", "second"]);
        let (_dir, model) = test_support::model(cx, plugins);

        model.update(cx, |model, cx| model.login_done(account, cx));
        cx.run_until_parked();

        assert_eq!(
            lines(&log),
            [
                format!("first login {uuid}"),
                format!("second login {uuid}")
            ]
        );
    }
}
