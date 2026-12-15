//! The login flow on the model: starting it, answering the steps, polling a
//! step that waits for something outside the launcher, and finishing with an
//! account.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use equil_api::wire::{Step, StepKind};
use equil_core::accounts::{AccountsError, ActiveAccount, LoginProgress};
use gpui::{AppContext as _, Context, SharedString};
use gpui_tokio::Tokio;

use super::rules::{
    Failure, card_after_use_failure, card_locks, clears_after_refusal, completes_elsewhere,
    field_values, focus_target, is_still_waiting, poll_delay, poll_every, poll_failures_after,
    polls_speak,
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

/// What an answer is checked against: the flow and the turn it was sent in.
#[derive(Clone, Copy)]
struct Ticket {
    generation: u64,
    turn: u64,
    kind: Kind,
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

    /// Answers the step on screen with what was typed. A form completed
    /// elsewhere has nothing to send: its polls answer it.
    pub fn login_submit(&mut self, cx: &mut Context<Self>) {
        let is_form = self
            .login
            .step
            .as_ref()
            .is_some_and(|step| step.kind == StepKind::Form && !completes_elsewhere(step));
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
        // A poll on its way now answers a step that is being left.
        self.login.turn += 1;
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
        let ticket = self.login_ticket(call.kind());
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
                model.login_progress(ticket, result, cx);
            })
            .ok();
        })
        .detach();
    }

    /// The ticket of a call of `kind` sent now.
    fn login_ticket(&self, kind: Kind) -> Ticket {
        Ticket {
            generation: self.login.generation,
            turn: self.login.turn,
            kind,
        }
    }

    fn login_progress(
        &mut self,
        ticket: Ticket,
        result: Result<LoginProgress, AccountsError>,
        cx: &mut Context<Self>,
    ) {
        let live = ticket.generation == self.login.generation
            && self.login.host.is_some_and(|host| self.login_visible(host));
        if !live {
            if matches!(result, Ok(LoginProgress::Done(_))) {
                // The account is stored, though nobody waits for it.
                self.reload_accounts(cx);
            }
            return;
        }
        if ticket.kind == Kind::Poll {
            self.login.polling = false;
            // Even a stale answer tells whether the backend can be reached.
            self.login.poll_failures = poll_failures_after(self.login.poll_failures, &result);
        }
        match result {
            // The backend has used the flow up and the account is stored:
            // whatever started meanwhile, the login is done.
            Ok(LoginProgress::Done(account)) => self.login_done(account, cx),
            // A poll sent before the step changed or a submit started; a
            // submit's answer once the flow is done.
            _ if ticket.turn != self.login.turn => {}
            Ok(LoginProgress::Step(step)) => {
                if ticket.kind == Kind::Poll && is_still_waiting(self.login.step.as_ref(), &step) {
                    // Nothing happened: the card stays as it is.
                    if polls_speak(&step) {
                        self.login.message = None;
                    }
                } else {
                    self.login_show(*step, cx);
                }
            }
            Err(error) => self.login_failed(ticket.kind, &error, cx),
        }
        // The next poll goes one delay after this answer, a longer one after
        // failures. A timer that the answer stopped stays stopped.
        if ticket.kind == Kind::Poll && self.login.poll_task.take().is_some() {
            self.login_follow_poll(cx);
        }
        cx.notify();
    }

    /// Puts `step` on screen with an input per field.
    fn login_show(&mut self, step: Step, cx: &mut Context<Self>) {
        self.login.turn += 1;
        // A poll still on its way keeps `polling` until its answer, which is
        // stale by now: one poll at a time.
        self.login.poll_task = None;
        self.login.busy = false;
        self.login.message = None;
        self.login.step_number += 1;
        // An answer came, so the backend can be reached again.
        self.login.poll_failures = 0;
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
        if step.kind == StepKind::External
            && let Some(url) = &step.url
        {
            open_in_browser(url);
        }
        self.login.step = Some(step);
        self.login_follow_poll(cx);
    }

    /// Starts or stops the polling of the step on screen, as [`poll_every`]
    /// says. Called when the step, the end of the flow or the window changes:
    /// nothing is polled while the window is hidden in the tray, and the
    /// polling goes on once it is back. After failed polls the timer waits
    /// longer, as [`poll_delay`] says.
    pub(crate) fn login_follow_poll(&mut self, cx: &mut Context<Self>) {
        let every = poll_every(
            self.login.step.as_ref(),
            self.login.ended,
            self.window.is_some(),
        );
        match every {
            Some(interval) if self.login.poll_task.is_none() => {
                let delay = poll_delay(interval, self.login.poll_failures);
                self.login_poll_every(delay, cx);
            }
            Some(_) => {}
            None => self.login.poll_task = None,
        }
    }

    /// Polls the step on screen every `delay` until the step is left. A tick
    /// sends nothing while a poll or a submit is on its way.
    fn login_poll_every(&mut self, delay: std::time::Duration, cx: &mut Context<Self>) {
        let generation = self.login.generation;
        self.login.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(delay).await;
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
        // A submit in flight goes first, and nothing is polled in the tray.
        if !self.login.polling && !self.login.busy && self.window.is_some() {
            self.login.polling = true;
            self.login_call(Call::Poll, cx);
        }
        true
    }

    /// The flow is done: the account is saved. Close the modal, then use it.
    fn login_done(&mut self, account: ActiveAccount, cx: &mut Context<Self>) {
        // Answers still on their way are for a flow that is over.
        self.login.turn += 1;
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
                // An ended flow takes no more answers, so nothing is focused
                // and nothing polled.
                self.login.focus = (!kinds.is_empty() && !self.login.ended)
                    .then(|| focus_target(&kinds, failure.clears_secrets()));
                self.sync_input_locks(cx);
                self.login_follow_poll(cx);
                self.login.message = Some(text);
            }
            Kind::Poll => {
                let speaks = self.login.step.as_ref().is_some_and(polls_speak);
                if failure.ends_flow(true) {
                    self.login.poll_task = None;
                    self.login.ended = true;
                    self.sync_input_locks(cx);
                    self.login.message = Some(text);
                } else if speaks {
                    self.login.message = Some(text);
                }
            }
        }
    }
}

/// What the player reads for a failure.
fn failure_text(failure: &Failure, cx: &gpui::App) -> SharedString {
    match failure {
        Failure::Backend { message, .. } => SharedString::from(message.clone()),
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

    use equil_api::client::{ApiClient, ClientError};
    use equil_api::wire::{Field, FieldKind};
    use equil_core::accounts::{Accounts, MemoryStore};
    use equil_publisher::serve::{ServeOptions, spawn};
    use gpui::{Entity, TestAppContext};

    use super::*;
    use crate::app::test_support::{self, Log, Recorder, lines};
    use crate::app::{LoginReason, Root};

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

    const HOST: Host = Host::Route(LoginReason::NoAccount);

    /// A code step that a chat message with buttons can approve meanwhile.
    fn code_step(message: &str) -> Step {
        Step {
            kind: StepKind::Form,
            title: Some("Двухфакторная проверка".to_owned()),
            message: Some(message.to_owned()),
            fields: vec![Field {
                id: "code".to_owned(),
                kind: FieldKind::Code,
                label: "Код".to_owned(),
            }],
            url: None,
            poll_interval: Some(2.0),
        }
    }

    fn refusal(message: &str) -> AccountsError {
        AccountsError::Api(ClientError::Api {
            status: 403,
            code: "forbidden".to_owned(),
            message: message.to_owned(),
        })
    }

    /// The login card with `step` on it, as if the backend had sent it. The
    /// model has no core, so no call goes out: each test hands the answers
    /// in itself, with the ticket the call would have had.
    fn card(
        cx: &mut TestAppContext,
        step: Step,
    ) -> (tempfile::TempDir, Entity<LauncherModel>, Log) {
        let (plugins, log) = Recorder::plugins(&["plugin"]);
        let (dir, model) = test_support::model(cx, plugins);
        model.update(cx, |model, cx| {
            model.set_route(Route::Login(LoginReason::NoAccount), cx);
            model.login_begin(HOST, cx);
            model.login_show(step, cx);
        });
        cx.run_until_parked();
        (dir, model, log)
    }

    fn code_input(model: &Entity<LauncherModel>, cx: &mut TestAppContext) -> Entity<TextInput> {
        model.read_with(cx, |model, _| model.login.inputs[0].input.clone())
    }

    fn type_code(input: &Entity<TextInput>, code: &str, cx: &mut TestAppContext) {
        input.update(cx, |input, cx| input.set_text(code, cx));
    }

    fn poll_ticket(model: &Entity<LauncherModel>, cx: &mut TestAppContext) -> Ticket {
        model.update(cx, |model, _| {
            model.login.polling = true;
            model.login_ticket(Kind::Poll)
        })
    }

    fn answer(
        model: &Entity<LauncherModel>,
        ticket: Ticket,
        result: Result<LoginProgress, AccountsError>,
        cx: &mut TestAppContext,
    ) {
        model.update(cx, |model, cx| model.login_progress(ticket, result, cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_poll_answering_the_same_step_keeps_what_was_typed(cx: &mut TestAppContext) {
        let step = code_step("Нажмите «Да, это я» в сообщении бота или введите код из него.");
        let (_dir, model, _) = card(cx, step.clone());
        let input = code_input(&model, cx);
        type_code(&input, "12", cx);
        model.update(cx, |model, _| {
            // The card has taken the focus; the last code did not get through.
            model.login.focus = None;
            model.login.message = Some("Нет соединения с сервером.".into());
        });

        let ticket = poll_ticket(&model, cx);
        answer(&model, ticket, Ok(LoginProgress::Step(Box::new(step))), cx);

        model.read_with(cx, |model, cx| {
            let login = &model.login;
            assert_eq!(login.inputs[0].input, input, "the input is the same");
            assert_eq!(input.read(cx).text(), "12");
            assert_eq!(login.step_number, 1);
            assert_eq!(login.focus, None, "the focus is not moved");
            assert!(login.message.is_some(), "a poll leaves a form's message");
            assert!(!login.polling && !login.ended && !login.busy);
        });
    }

    #[gpui::test]
    fn a_poll_answered_done_logs_in(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let account = steve(&runtime);
        let uuid = account.info().uuid;
        let (_dir, model, log) = card(cx, code_step("Нажмите «Да, это я»."));

        let ticket = poll_ticket(&model, cx);
        answer(&model, ticket, Ok(LoginProgress::Done(account)), cx);

        assert_eq!(lines(&log), [format!("plugin login {uuid}")]);
        model.read_with(cx, |model, _| assert!(model.login.poll_task.is_none()));
    }

    #[gpui::test]
    fn a_poll_refused_ends_the_flow_with_the_message(cx: &mut TestAppContext) {
        let (_dir, model, _) = card(cx, code_step("Нажмите «Да, это я»."));
        let input = code_input(&model, cx);
        type_code(&input, "12", cx);
        let denied = "Вход отклонён кнопкой «Нет» в сообщении бота. Начните вход заново.";

        let ticket = poll_ticket(&model, cx);
        answer(&model, ticket, Err(refusal(denied)), cx);

        model.read_with(cx, |model, cx| {
            let login = &model.login;
            assert!(login.ended);
            assert_eq!(login.message.as_ref().map(|m| m.as_ref()), Some(denied));
            assert!(login.poll_task.is_none());
            assert!(input.read(cx).is_disabled());
        });
    }

    #[gpui::test]
    fn a_poll_answer_after_a_submit_started_or_the_step_changed_is_ignored(
        cx: &mut TestAppContext,
    ) {
        let step = code_step("Нажмите «Да, это я».");
        let (_dir, model, log) = card(cx, step.clone());
        let input = code_input(&model, cx);
        let ticket = poll_ticket(&model, cx);

        // The player sends a code while the poll is on its way.
        type_code(&input, "123456", cx);
        let submit = model.update(cx, |model, cx| {
            model.login_submit(cx);
            model.login_ticket(Kind::Submit)
        });
        let other = code_step("Другой шаг.");
        answer(&model, ticket, Ok(LoginProgress::Step(Box::new(other))), cx);
        answer(&model, ticket, Err(refusal("Код истёк.")), cx);
        model.read_with(cx, |model, _| {
            let login = &model.login;
            assert_eq!(login.step.as_ref(), Some(&step), "the step stays");
            assert_eq!(login.step_number, 1);
            assert!(login.busy, "the submit is still on its way");
            assert!(!login.ended && login.message.is_none());
            assert!(!login.polling, "the next poll may go");
        });

        // The submit's own answer counts: a wrong code shows the step again.
        let wrong = code_step("Неверный код. Попробуйте ещё раз.");
        answer(
            &model,
            submit,
            Ok(LoginProgress::Step(Box::new(wrong.clone()))),
            cx,
        );
        // A poll sent before that step was shown is stale too.
        answer(&model, ticket, Err(refusal("Код истёк.")), cx);
        model.read_with(cx, |model, _| {
            let login = &model.login;
            assert_eq!(login.step.as_ref(), Some(&wrong));
            assert_eq!(login.step_number, 2);
            assert!(!login.busy && !login.ended && login.message.is_none());
        });
        assert!(lines(&log).is_empty());
    }

    #[gpui::test]
    fn a_poll_answered_done_after_a_submit_started_still_logs_in(cx: &mut TestAppContext) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let account = steve(&runtime);
        let uuid = account.info().uuid;
        let (_dir, model, log) = card(cx, code_step("Нажмите «Да, это я»."));
        let input = code_input(&model, cx);
        let ticket = poll_ticket(&model, cx);
        type_code(&input, "123456", cx);
        let submit = model.update(cx, |model, cx| {
            model.login_submit(cx);
            model.login_ticket(Kind::Submit)
        });

        // «Да» was pressed before the code came: the backend has used the
        // flow up, so the code finds no flow.
        answer(&model, ticket, Ok(LoginProgress::Done(account)), cx);
        answer(&model, submit, Err(AccountsError::NotStarted), cx);

        assert_eq!(lines(&log), [format!("plugin login {uuid}")]);
        model.read_with(cx, |model, _| {
            assert!(model.login.message.is_none(), "the late answer is not told");
            assert!(!model.login.ended);
        });
    }

    #[gpui::test]
    fn nothing_is_polled_while_the_window_is_hidden(cx: &mut TestAppContext) {
        // No window: the launcher is in the tray.
        let (_dir, model, _) = card(cx, code_step("Нажмите «Да, это я»."));
        let polling = |cx: &mut TestAppContext| model.read_with(cx, |model, _| model.login.polling);
        let timer = |cx: &mut TestAppContext| {
            model.read_with(cx, |model, _| model.login.poll_task.is_some())
        };
        assert!(!timer(cx));
        cx.executor().advance_clock(Duration::from_secs(10));
        cx.run_until_parked();
        assert!(!polling(cx));
        // A timer left over would not poll either.
        model.update(cx, |model, cx| {
            let generation = model.login.generation;
            assert!(model.login_poll(generation, cx));
        });
        assert!(!polling(cx));

        // The window is shown: now the step is polled.
        let window = cx.add_window(|window, cx| Root::new(model.clone(), window, cx));
        model.update(cx, |model, cx| {
            model.window = Some(window);
            model.login_follow_poll(cx);
        });
        assert!(timer(cx));
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert!(polling(cx), "a poll went out");

        // Hidden again: the timer stops.
        model.update(cx, |model, cx| {
            model.login.polling = false;
            model.window = None;
            model.login_follow_poll(cx);
        });
        assert!(!timer(cx));
        cx.executor().advance_clock(Duration::from_secs(10));
        cx.run_until_parked();
        assert!(!polling(cx));
    }

    const DENIED: &str = "Вход отклонён кнопкой «Нет» в сообщении бота. Начните вход заново.";
    const USED_UP: &str = "Код истёк или попытки закончились. Начните вход заново.";
    const EXPIRED: &str = "Время на вход истекло. Начните вход заново.";

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap()
    }

    /// A form with no fields: the player can only approve the login in the
    /// chat message, and the launcher waits for it.
    fn approval_step(message: &str) -> Step {
        Step {
            fields: Vec::new(),
            ..code_step(message)
        }
    }

    fn rejected(status: u16, code: &str, message: &str) -> AccountsError {
        AccountsError::Api(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }

    /// A network failure: the call of a backend that no longer listens.
    fn no_connection(runtime: &tokio::runtime::Runtime) -> AccountsError {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        drop(listener);
        let api = ApiClient::new(url.parse().unwrap()).unwrap();
        let error = runtime.block_on(api.meta()).unwrap_err();
        assert!(matches!(error, ClientError::Network(_)), "{error:?}");
        AccountsError::Api(error)
    }

    /// Shows the window, so the step on screen is polled.
    fn show_window(model: &Entity<LauncherModel>, cx: &mut TestAppContext) {
        let window = cx.add_window(|window, cx| Root::new(model.clone(), window, cx));
        model.update(cx, |model, cx| {
            model.window = Some(window);
            model.login_follow_poll(cx);
        });
        cx.run_until_parked();
    }

    /// Moves the clock on by `seconds`; whether a poll is on its way then.
    fn polled_after(model: &Entity<LauncherModel>, seconds: u64, cx: &mut TestAppContext) -> bool {
        cx.executor().advance_clock(Duration::from_secs(seconds));
        cx.run_until_parked();
        model.read_with(cx, |model, _| model.login.polling)
    }

    /// The ticket of the poll that the timer sent.
    fn sent_poll(model: &Entity<LauncherModel>, cx: &mut TestAppContext) -> Ticket {
        model.read_with(cx, |model, _| {
            assert!(model.login.polling, "a poll is on its way");
            model.login_ticket(Kind::Poll)
        })
    }

    fn message(model: &Entity<LauncherModel>, cx: &mut TestAppContext) -> Option<String> {
        model.read_with(cx, |model, _| {
            model.login.message.as_ref().map(|m| m.to_string())
        })
    }

    #[gpui::test]
    fn failed_polls_wait_longer_and_leave_the_form_usable(cx: &mut TestAppContext) {
        let runtime = runtime();
        let step = code_step("Нажмите «Да, это я» в сообщении бота или введите код.");
        let (_dir, model, log) = card(cx, step.clone());
        let input = code_input(&model, cx);
        type_code(&input, "12", cx);
        show_window(&model, cx);
        let usable = |cx: &mut TestAppContext| {
            model.read_with(cx, |model, cx| {
                let login = &model.login;
                assert!(
                    login.message.is_none(),
                    "a failed poll is not told on a form"
                );
                assert!(!login.ended && !login.busy && !login.polling);
                assert_eq!(input.read(cx).text(), "12");
                assert!(!input.read(cx).is_disabled());
                login.poll_failures
            })
        };

        assert!(polled_after(&model, 2, cx));
        let poll = sent_poll(&model, cx);
        answer(&model, poll, Err(no_connection(&runtime)), cx);
        assert_eq!(usable(cx), 1);
        // The next poll goes 4 s after the failure, not 2.
        assert!(!polled_after(&model, 2, cx));
        assert!(polled_after(&model, 2, cx));

        // A server error with a message is no refusal either: 8 s.
        let poll = sent_poll(&model, cx);
        answer(
            &model,
            poll,
            Err(rejected(500, "internal", "Ошибка на сервере.")),
            cx,
        );
        assert_eq!(usable(cx), 2);
        assert!(!polled_after(&model, 7, cx));
        assert!(polled_after(&model, 1, cx));

        // A proxy's error without a body: 16 s.
        let poll = sent_poll(&model, cx);
        let proxy = AccountsError::Api(ClientError::Status { status: 502 });
        answer(&model, poll, Err(proxy), cx);
        assert_eq!(usable(cx), 3);
        assert!(!polled_after(&model, 15, cx));
        assert!(polled_after(&model, 1, cx));

        // An answer brings the interval back.
        let poll = sent_poll(&model, cx);
        answer(&model, poll, Ok(LoginProgress::Step(Box::new(step))), cx);
        assert_eq!(usable(cx), 0);
        assert!(polled_after(&model, 2, cx));
        assert!(lines(&log).is_empty());
    }

    #[gpui::test]
    fn a_poll_answered_expired_or_used_up_ends_the_flow_with_the_message(cx: &mut TestAppContext) {
        for (status, code, text) in [
            (400, "invalid_request", EXPIRED),
            (403, "forbidden", USED_UP),
        ] {
            let (_dir, model, log) = card(cx, code_step("Нажмите «Да, это я»."));
            let input = code_input(&model, cx);
            type_code(&input, "12", cx);

            let ticket = poll_ticket(&model, cx);
            answer(&model, ticket, Err(rejected(status, code, text)), cx);

            assert_eq!(message(&model, cx).as_deref(), Some(text));
            model.read_with(cx, |model, cx| {
                assert!(model.login.ended);
                assert!(model.login.poll_task.is_none());
                assert!(input.read(cx).is_disabled());
            });
            assert!(lines(&log).is_empty());
        }
    }

    #[gpui::test]
    fn a_poll_answer_after_a_code_logged_in_is_ignored(cx: &mut TestAppContext) {
        let runtime = runtime();
        let account = steve(&runtime);
        let uuid = account.info().uuid;
        let step = code_step("Нажмите «Да, это я».");
        let (_dir, model, log) = card(cx, step.clone());
        let input = code_input(&model, cx);
        let poll = poll_ticket(&model, cx);
        type_code(&input, "123456", cx);
        let submit = model.update(cx, |model, cx| {
            model.login_submit(cx);
            model.login_ticket(Kind::Submit)
        });

        // The code took the factor first; the poll that was on its way found
        // the flow used up, or no flow at all.
        answer(&model, submit, Ok(LoginProgress::Done(account)), cx);
        answer(&model, poll, Err(rejected(403, "forbidden", USED_UP)), cx);
        answer(&model, poll, Ok(LoginProgress::Step(Box::new(step))), cx);
        answer(&model, poll, Err(AccountsError::NotStarted), cx);

        assert_eq!(lines(&log), [format!("plugin login {uuid}")]);
        assert_eq!(message(&model, cx), None, "the late answers are not told");
        model.read_with(cx, |model, _| {
            assert!(!model.login.ended);
            assert!(model.login.poll_task.is_none());
        });
    }

    #[gpui::test]
    fn a_form_without_a_poll_interval_is_never_polled(cx: &mut TestAppContext) {
        let step = Step {
            poll_interval: None,
            ..code_step("Введите код из приложения-аутентификатора или код восстановления.")
        };
        let (_dir, model, _) = card(cx, step);
        show_window(&model, cx);
        model.read_with(cx, |model, _| assert!(model.login.poll_task.is_none()));
        assert!(!polled_after(&model, 120, cx));

        // Its code is sent as before.
        let input = code_input(&model, cx);
        type_code(&input, "123456", cx);
        model.update(cx, |model, cx| model.login_submit(cx));
        model.read_with(cx, |model, cx| {
            assert!(model.login.busy);
            assert!(input.read(cx).is_disabled());
        });
    }

    #[gpui::test]
    fn a_form_without_fields_waits_and_is_polled(cx: &mut TestAppContext) {
        let runtime = runtime();
        let step = approval_step("Нажмите «Да, это я» в сообщении бота.");
        let (_dir, model, log) = card(cx, step.clone());
        model.read_with(cx, |model, _| {
            assert!(model.login.inputs.is_empty());
            assert_eq!(model.login.focus, None);
        });
        // There is nothing to send.
        model.update(cx, |model, cx| model.login_submit(cx));
        model.read_with(cx, |model, _| assert!(!model.login.busy));

        show_window(&model, cx);
        assert!(polled_after(&model, 2, cx));
        let poll = sent_poll(&model, cx);
        answer(
            &model,
            poll,
            Ok(LoginProgress::Step(Box::new(step.clone()))),
            cx,
        );
        model.read_with(cx, |model, _| {
            assert_eq!(model.login.step_number, 1, "the card stays as it is");
            assert!(!model.login.polling && !model.login.ended);
        });

        // With nothing else on the card, a failed poll says so, and the next
        // poll that gets through takes it back.
        assert!(polled_after(&model, 2, cx));
        let poll = sent_poll(&model, cx);
        answer(&model, poll, Err(no_connection(&runtime)), cx);
        assert_eq!(
            message(&model, cx).as_deref(),
            Some("No connection to the server. Check your internet and try again.")
        );
        model.read_with(cx, |model, _| assert!(!model.login.ended));
        assert!(polled_after(&model, 4, cx));
        let poll = sent_poll(&model, cx);
        answer(&model, poll, Ok(LoginProgress::Step(Box::new(step))), cx);
        assert_eq!(message(&model, cx), None);
        assert!(lines(&log).is_empty());
    }

    #[gpui::test]
    fn a_form_without_fields_logs_in_once_approved(cx: &mut TestAppContext) {
        let runtime = runtime();
        let account = steve(&runtime);
        let uuid = account.info().uuid;
        let (_dir, model, log) = card(cx, approval_step("Нажмите «Да, это я»."));
        show_window(&model, cx);
        assert!(polled_after(&model, 2, cx));

        let poll = sent_poll(&model, cx);
        answer(&model, poll, Ok(LoginProgress::Done(account)), cx);

        assert_eq!(lines(&log), [format!("plugin login {uuid}")]);
        model.read_with(cx, |model, _| assert!(model.login.poll_task.is_none()));
    }

    #[gpui::test]
    fn a_form_without_fields_ends_with_the_refusal(cx: &mut TestAppContext) {
        for (status, code, text) in [
            (403, "forbidden", DENIED),
            (403, "forbidden", USED_UP),
            (400, "invalid_request", EXPIRED),
        ] {
            let (_dir, model, log) = card(cx, approval_step("Нажмите «Да, это я»."));
            show_window(&model, cx);
            assert!(polled_after(&model, 2, cx));

            let poll = sent_poll(&model, cx);
            answer(&model, poll, Err(rejected(status, code, text)), cx);

            assert_eq!(message(&model, cx).as_deref(), Some(text));
            model.read_with(cx, |model, _| {
                assert!(model.login.ended);
                assert!(model.login.poll_task.is_none());
            });
            assert!(!polled_after(&model, 60, cx));
            assert!(lines(&log).is_empty());
        }
    }

    #[gpui::test]
    fn leaving_a_form_without_fields_stops_its_polls(cx: &mut TestAppContext) {
        let (_dir, model, _) = card(cx, approval_step("Нажмите «Да, это я»."));
        show_window(&model, cx);
        model.read_with(cx, |model, _| assert!(model.login.poll_task.is_some()));

        // "Назад".
        model.update(cx, |model, cx| model.set_route(Route::Main, cx));
        cx.run_until_parked();

        model.read_with(cx, |model, _| {
            assert!(model.login.host.is_none());
            assert!(model.login.poll_task.is_none());
        });
        assert!(!polled_after(&model, 60, cx));
    }

    #[gpui::test]
    fn a_poll_answered_with_another_step_shows_it(cx: &mut TestAppContext) {
        let (_dir, model, _) = card(cx, approval_step("Нажмите «Да, это я»."));
        let other = code_step("Введите код из приложения-аутентификатора.");

        let poll = poll_ticket(&model, cx);
        answer(
            &model,
            poll,
            Ok(LoginProgress::Step(Box::new(other.clone()))),
            cx,
        );

        model.read_with(cx, |model, _| {
            let login = &model.login;
            assert_eq!(login.step.as_ref(), Some(&other));
            assert_eq!(login.step_number, 2);
            assert_eq!(login.inputs.len(), 1);
            assert!(!login.polling && !login.busy && !login.ended);
        });
    }
}
