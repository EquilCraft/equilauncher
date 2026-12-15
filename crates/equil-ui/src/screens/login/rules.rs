//! The pure rules of the login steps: what is sent, what is cleared, which
//! step is polled and how often, and what a failure means. No GPUI here, so
//! every rule sits under a plain unit test.

use std::collections::BTreeMap;
use std::time::Duration;

use equil_api::client::ClientError;
use equil_api::wire::{FieldKind, Step, StepKind};
use equil_core::accounts::AccountsError;

use super::Host;

/// How often a step is polled when the backend names no usable interval.
pub const DEFAULT_POLL: Duration = Duration::from_secs(2);

/// The shortest interval between two polls, whatever the backend names.
pub const MIN_POLL: Duration = Duration::from_secs(1);

/// The longest interval between two polls, whatever the backend names, so a
/// step completed elsewhere is noticed within a minute.
pub const MAX_POLL: Duration = Duration::from_secs(60);

/// The longest wait after failed polls, unless the interval is longer.
pub const MAX_POLL_BACKOFF: Duration = Duration::from_secs(30);

/// The values to submit: the entered text by field id.
pub fn field_values<'a>(
    fields: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> BTreeMap<String, String> {
    fields
        .into_iter()
        .map(|(id, text)| (id.to_owned(), text.to_owned()))
        .collect()
}

/// Whether a field is emptied after the backend refused the step. A refused
/// password or code is never worth keeping; the login stays.
pub fn clears_after_refusal(kind: FieldKind) -> bool {
    matches!(kind, FieldKind::Password | FieldKind::Code)
}

/// The field that takes the focus: the first one a refusal emptied, else the
/// first field.
pub fn focus_target(kinds: &[FieldKind], after_refusal: bool) -> usize {
    if after_refusal && let Some(index) = kinds.iter().position(|k| clears_after_refusal(*k)) {
        return index;
    }
    0
}

/// The time between two polls of a step: the backend's interval in seconds,
/// kept between [`MIN_POLL`] and [`MAX_POLL`], else [`DEFAULT_POLL`]. An
/// interval that is not a positive finite number would spin or panic, so it
/// counts as absent.
pub fn poll_interval(seconds: Option<f64>) -> Duration {
    seconds
        .filter(|s| s.is_finite() && *s > 0.0)
        .and_then(|s| Duration::try_from_secs_f64(s.min(MAX_POLL.as_secs_f64())).ok())
        .map_or(DEFAULT_POLL, |interval| interval.clamp(MIN_POLL, MAX_POLL))
}

/// The wait before the next poll: `interval`, doubled for every poll in a row
/// that failed in a way that may pass (see [`poll_failures_after`]), up to
/// [`MAX_POLL_BACKOFF`] or `interval` when that is longer. A backend that is
/// down or a network that is gone is not asked every interval.
pub fn poll_delay(interval: Duration, failures: u32) -> Duration {
    let cap = interval.max(MAX_POLL_BACKOFF);
    interval
        .saturating_mul(2u32.saturating_pow(failures))
        .min(cap)
}

/// The failed polls in a row once a poll's answer is in: one more when the
/// poll failed in a way that may pass, else none. Only the polls count: a
/// failed submit tells the player by itself.
pub fn poll_failures_after<T>(failures: u32, answer: &Result<T, AccountsError>) -> u32 {
    match answer {
        Err(error) if !Failure::of(error).ends_flow(true) => failures.saturating_add(1),
        _ => 0,
    }
}

/// How often the step on screen is polled, or `None` when it is not. An
/// `external` step is polled until it is left. A `form` step is polled only
/// when it names a `poll_interval`: a step that the player can also complete
/// outside the launcher, such as with a button in a chat message, or only
/// there when it has no fields. Nothing is polled once the flow has ended,
/// nor while the window is hidden in the tray.
pub fn poll_every(step: Option<&Step>, ended: bool, window_shown: bool) -> Option<Duration> {
    let step = step.filter(|_| !ended && window_shown)?;
    let polled = match step.kind {
        StepKind::External => true,
        StepKind::Form => step.poll_interval.is_some(),
    };
    polled.then(|| poll_interval(step.poll_interval))
}

/// Whether the player completes `step` outside the launcher only: a polled
/// `form` with no fields. The card waits on it: nothing to type, nothing to
/// send, so no "Продолжить".
pub fn completes_elsewhere(step: &Step) -> bool {
    step.kind == StepKind::Form && step.fields.is_empty() && step.poll_interval.is_some()
}

/// Whether the polls of `step` speak on the card: tell a failure that may
/// pass, and take it back once a poll gets through. An `external` step and a
/// form completed elsewhere have nothing else to tell how the wait goes. On a
/// form with fields the message answers what the player sent, so a poll
/// leaves it alone. A poll that ends the flow always tells why.
pub fn polls_speak(step: &Step) -> bool {
    step.kind == StepKind::External || completes_elsewhere(step)
}

/// Whether "Начать заново" shows: from the second step on, whenever the flow
/// cannot go on by itself, and whenever a refusal or an error is on screen,
/// which may come from a flow that is gone.
pub fn shows_start_over(step_number: usize, ended: bool, has_message: bool) -> bool {
    step_number >= 2 || ended || has_message
}

/// Whether a step that waits for something outside the launcher (an
/// `external` step, a form completed elsewhere) still shows the spinner and
/// "waiting": not once the flow has ended, when nothing is polled any more.
pub fn shows_waiting(ended: bool) -> bool {
    !ended
}

/// What the card lets the player touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardLocks {
    /// The inputs take no focus and no edits.
    pub inputs_locked: bool,
    /// The main button (Continue) ignores clicks.
    pub main_disabled: bool,
}

/// The locks of a card: a call in flight locks the inputs (the button spins
/// by itself), and a flow that has ended locks both, leaving only "Начать
/// заново" and "Назад".
pub fn card_locks(busy: bool, ended: bool) -> CardLocks {
    CardLocks {
        inputs_locked: busy || ended,
        main_disabled: ended,
    }
}

/// Whether the login card on the login route has a way back to the main
/// screen: only when an account is in use to go back to.
pub fn card_can_cancel(has_current_account: bool) -> bool {
    has_current_account
}

/// What the card shows once the final call (the servers of the new account)
/// failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardAfterUse {
    /// The card no longer spins.
    pub busy: bool,
    /// The flow is over, so "Начать заново" shows: the account is saved and
    /// the finished flow cannot be answered again.
    pub ended: bool,
}

/// The card state after a failed use of the new account, or `None` when no
/// card is on screen to tell: the modal is already closed, and the host
/// screen of an older flow is gone.
pub fn card_after_use_failure(host: Option<Host>, visible: bool) -> Option<CardAfterUse> {
    match host {
        Some(Host::Route(_)) if visible => Some(CardAfterUse {
            busy: false,
            ended: true,
        }),
        _ => None,
    }
}

/// Whether a poll's answer is the step already on screen: the backend is
/// still waiting, so nothing changes. The inputs keep what was typed, the
/// focus and the caret, and the browser is not opened again.
pub fn is_still_waiting(current: Option<&Step>, next: &Step) -> bool {
    current == Some(next)
}

/// What a failed login call means to the player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The backend answered an error; its message is shown verbatim.
    Backend {
        message: String,
        status: u16,
    },
    /// The account was accepted but the list is full.
    TooManyAccounts(usize),
    NoConnection,
    /// Anything else the backend or its answer did.
    Server,
    /// The launcher's own storage failed.
    Local(String),
}

impl Failure {
    pub fn of(error: &AccountsError) -> Self {
        match error {
            AccountsError::Api(ClientError::Api {
                message, status, ..
            }) => Self::Backend {
                message: message.clone(),
                status: *status,
            },
            AccountsError::Api(ClientError::Network(_)) => Self::NoConnection,
            AccountsError::Api(_) => Self::Server,
            AccountsError::TooManyAccounts { max } => Self::TooManyAccounts(*max),
            other => Self::Local(other.to_string()),
        }
    }

    /// A failure that may pass by itself and comes with no message of the
    /// backend: nothing is cleared, the player or the poll tries again.
    pub fn is_transient(&self) -> bool {
        matches!(self, Self::NoConnection | Self::Server)
    }

    /// Whether the password and code fields are emptied.
    pub fn clears_secrets(&self) -> bool {
        !self.is_transient()
    }

    /// Whether the flow cannot go on after this failure. A refused form can be
    /// answered again; a refused poll, a full account list and a storage
    /// failure end it. A poll that the backend could not answer for now, with
    /// a `5xx`, `408` or `429`, is no refusal: the next poll may get through.
    pub fn ends_flow(&self, polling: bool) -> bool {
        match self {
            Self::TooManyAccounts(_) | Self::Local(_) => true,
            Self::Backend { status, .. } => polling && !answers_later(*status),
            Self::NoConnection | Self::Server => false,
        }
    }
}

/// An HTTP status that asks to try again later rather than refuses.
fn answers_later(status: u16) -> bool {
    status >= 500 || status == 408 || status == 429
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::LoginReason;

    fn step(url: &str) -> Step {
        Step {
            kind: StepKind::External,
            title: None,
            message: None,
            fields: Vec::new(),
            url: url.parse().ok(),
            poll_interval: None,
        }
    }

    fn api(message: &str) -> AccountsError {
        AccountsError::Api(ClientError::Api {
            status: 403,
            code: "forbidden".to_owned(),
            message: message.to_owned(),
        })
    }

    #[test]
    fn the_values_map_the_texts_by_field_id() {
        let values = field_values([("login", "Steve"), ("password", "hunter2")]);
        assert_eq!(values.len(), 2);
        assert_eq!(values["login"], "Steve");
        assert_eq!(values["password"], "hunter2");
        assert!(field_values([]).is_empty());
    }

    #[test]
    fn a_refusal_clears_passwords_and_codes_only() {
        assert!(!clears_after_refusal(FieldKind::Text));
        assert!(clears_after_refusal(FieldKind::Password));
        assert!(clears_after_refusal(FieldKind::Code));
    }

    #[test]
    fn the_focus_goes_to_the_first_cleared_field_after_a_refusal() {
        let kinds = [FieldKind::Text, FieldKind::Password];
        assert_eq!(focus_target(&kinds, false), 0);
        assert_eq!(focus_target(&kinds, true), 1);
        assert_eq!(focus_target(&[FieldKind::Text], true), 0);
        assert_eq!(focus_target(&[], true), 0);
    }

    #[test]
    fn the_poll_interval_defaults_to_two_seconds() {
        assert_eq!(poll_interval(None), Duration::from_secs(2));
        assert_eq!(poll_interval(Some(2.0)), Duration::from_secs(2));
        assert_eq!(poll_interval(Some(2.5)), Duration::from_millis(2500));
        assert_eq!(poll_interval(Some(5.0)), Duration::from_secs(5));
    }

    #[test]
    fn an_unusable_poll_interval_counts_as_absent() {
        for bad in [
            0.0,
            -0.0,
            -1.0,
            -1e30,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            assert_eq!(poll_interval(Some(bad)), DEFAULT_POLL, "{bad}");
        }
    }

    #[test]
    fn the_poll_interval_is_kept_between_one_second_and_a_minute() {
        for tiny in [f64::MIN_POSITIVE, 1e-9, 0.001, 0.5, 0.999] {
            assert_eq!(poll_interval(Some(tiny)), MIN_POLL, "{tiny}");
        }
        assert_eq!(poll_interval(Some(1.0)), MIN_POLL);
        assert_eq!(poll_interval(Some(60.0)), MAX_POLL);
        for huge in [60.5, 3600.0, 1e9, 1e30, f64::MAX] {
            assert_eq!(poll_interval(Some(huge)), MAX_POLL, "{huge}");
        }
    }

    #[test]
    fn failed_polls_in_a_row_double_the_wait_up_to_half_a_minute() {
        let two = Duration::from_secs(2);
        let waits: Vec<_> = (0..7).map(|failures| poll_delay(two, failures)).collect();
        assert_eq!(
            waits,
            [2, 4, 8, 16, 30, 30, 30].map(Duration::from_secs),
            "the cap holds"
        );
        assert_eq!(poll_delay(two, u32::MAX), MAX_POLL_BACKOFF);
        // A longer interval than the cap is kept, never shortened.
        assert_eq!(poll_delay(MAX_POLL, 0), MAX_POLL);
        assert_eq!(poll_delay(MAX_POLL, 3), MAX_POLL);
        assert_eq!(poll_delay(Duration::from_secs(20), 1), MAX_POLL_BACKOFF);
    }

    #[test]
    fn only_a_poll_failure_that_may_pass_counts() {
        let waiting: Result<(), AccountsError> = Ok(());
        assert_eq!(poll_failures_after(3, &waiting), 0);
        let may_pass = [
            AccountsError::Api(ClientError::Status { status: 502 }),
            AccountsError::Api(ClientError::Decode("x".to_owned())),
            AccountsError::Api(ClientError::Api {
                status: 500,
                code: "internal".to_owned(),
                message: "Ошибка на сервере. Попробуйте позже.".to_owned(),
            }),
        ];
        for error in may_pass {
            assert_eq!(poll_failures_after(0, &Err::<(), _>(error)), 1);
        }
        assert_eq!(
            poll_failures_after(u32::MAX, &Err::<(), _>(server_error(503))),
            u32::MAX
        );
        // A refusal ends the flow, so nothing is left to wait for.
        assert_eq!(poll_failures_after(2, &Err::<(), _>(api("Нет."))), 0);
        let gone = AccountsError::NotStarted;
        assert_eq!(poll_failures_after(2, &Err::<(), _>(gone)), 0);
    }

    fn server_error(status: u16) -> AccountsError {
        AccountsError::Api(ClientError::Api {
            status,
            code: "internal".to_owned(),
            message: "Ошибка на сервере. Попробуйте позже.".to_owned(),
        })
    }

    fn code_step(poll_interval: Option<f64>) -> Step {
        Step {
            kind: StepKind::Form,
            title: None,
            message: None,
            fields: vec![equil_api::wire::Field {
                id: "code".to_owned(),
                kind: FieldKind::Code,
                label: "Код".to_owned(),
            }],
            url: None,
            poll_interval,
        }
    }

    #[test]
    fn an_external_step_is_always_polled_and_a_form_only_with_an_interval() {
        let external = step("https://example.org/login");
        assert_eq!(poll_every(Some(&external), false, true), Some(DEFAULT_POLL));
        let approvable = code_step(Some(3.0));
        assert_eq!(
            poll_every(Some(&approvable), false, true),
            Some(Duration::from_secs(3))
        );
        assert_eq!(poll_every(Some(&code_step(None)), false, true), None);
        // An interval that cannot be used still asks for polls.
        assert_eq!(
            poll_every(Some(&code_step(Some(0.0))), false, true),
            Some(DEFAULT_POLL)
        );
        assert_eq!(poll_every(None, false, true), None);
    }

    #[test]
    fn nothing_is_polled_after_the_end_or_in_the_tray() {
        for polled in [step("https://example.org/login"), code_step(Some(2.0))] {
            assert_eq!(poll_every(Some(&polled), true, true), None);
            assert_eq!(poll_every(Some(&polled), false, false), None);
        }
    }

    /// A form with no fields: completed outside the launcher only when polled.
    fn approval_step(poll_interval: Option<f64>) -> Step {
        Step {
            fields: Vec::new(),
            ..code_step(poll_interval)
        }
    }

    #[test]
    fn only_a_polled_form_without_fields_is_completed_elsewhere() {
        assert!(completes_elsewhere(&approval_step(Some(2.0))));
        // An interval that cannot be used still means the form is polled.
        assert!(completes_elsewhere(&approval_step(Some(0.0))));
        assert!(!completes_elsewhere(&approval_step(None)));
        assert!(!completes_elsewhere(&code_step(Some(2.0))));
        assert!(!completes_elsewhere(&code_step(None)));
        assert!(!completes_elsewhere(&step("https://example.org/login")));
    }

    #[test]
    fn a_polled_form_without_fields_is_polled() {
        assert_eq!(
            poll_every(Some(&approval_step(Some(2.0))), false, true),
            Some(Duration::from_secs(2))
        );
        assert_eq!(
            poll_every(Some(&approval_step(Some(2.0))), true, true),
            None
        );
        assert_eq!(poll_every(Some(&approval_step(None)), false, true), None);
    }

    #[test]
    fn only_the_polls_of_a_step_with_nothing_to_type_speak() {
        assert!(polls_speak(&step("https://example.org/login")));
        assert!(polls_speak(&approval_step(Some(2.0))));
        assert!(!polls_speak(&code_step(Some(2.0))));
        assert!(!polls_speak(&code_step(None)));
    }

    #[test]
    fn start_over_shows_from_the_second_step() {
        assert!(!shows_start_over(0, false, false));
        assert!(!shows_start_over(1, false, false));
        assert!(shows_start_over(2, false, false));
        assert!(shows_start_over(3, false, false));
        // A flow that cannot go on offers it at once.
        assert!(shows_start_over(1, true, false));
    }

    #[test]
    fn start_over_shows_with_any_message_on_the_first_step() {
        // "Время на вход истекло": the first form of a dead flow is not stuck.
        assert!(shows_start_over(1, false, true));
        assert!(shows_start_over(0, false, true));
    }

    #[test]
    fn an_ended_external_step_stops_saying_it_waits() {
        assert!(shows_waiting(false));
        assert!(!shows_waiting(true));
    }

    #[test]
    fn an_ended_card_disables_continue_and_the_inputs() {
        let ended = card_locks(false, true);
        assert!(ended.inputs_locked);
        assert!(ended.main_disabled);
        let busy = card_locks(true, false);
        assert!(busy.inputs_locked);
        assert!(!busy.main_disabled);
        let idle = card_locks(false, false);
        assert!(!idle.inputs_locked);
        assert!(!idle.main_disabled);
        // The way out stays open.
        assert!(shows_start_over(1, true, false));
    }

    #[test]
    fn the_card_offers_a_way_back_only_with_an_account_in_use() {
        assert!(card_can_cancel(true));
        assert!(!card_can_cancel(false));
    }

    #[test]
    fn a_failed_use_of_the_account_frees_the_card_and_offers_start_over() {
        let host = Some(Host::Route(LoginReason::NoAccount));
        let card = card_after_use_failure(host, true).unwrap();
        assert!(!card.busy);
        assert!(card.ended);
        assert!(shows_start_over(1, card.ended, false));
    }

    #[test]
    fn a_failed_use_of_the_account_tells_no_card_that_is_gone() {
        let route = Some(Host::Route(LoginReason::NoAccount));
        assert_eq!(card_after_use_failure(route, false), None);
        assert_eq!(card_after_use_failure(Some(Host::Modal), true), None);
        assert_eq!(card_after_use_failure(None, true), None);
    }

    #[test]
    fn a_poll_answering_with_the_same_step_changes_nothing() {
        let waiting = step("https://example.org/login");
        assert!(is_still_waiting(Some(&waiting), &waiting.clone()));
        assert!(!is_still_waiting(
            Some(&waiting),
            &step("https://example.org/other")
        ));
        assert!(!is_still_waiting(None, &waiting));
    }

    #[test]
    fn the_backend_message_is_kept_verbatim() {
        assert_eq!(
            Failure::of(&api("Неверный логин или пароль.")),
            Failure::Backend {
                message: "Неверный логин или пароль.".to_owned(),
                status: 403,
            }
        );
    }

    #[test]
    fn failures_are_told_apart() {
        assert_eq!(
            Failure::of(&AccountsError::TooManyAccounts { max: 3 }),
            Failure::TooManyAccounts(3)
        );
        assert_eq!(
            Failure::of(&AccountsError::Api(ClientError::Status { status: 503 })),
            Failure::Server
        );
        assert_eq!(
            Failure::of(&AccountsError::Api(ClientError::Decode("x".to_owned()))),
            Failure::Server
        );
        assert!(matches!(
            Failure::of(&AccountsError::NotStarted),
            Failure::Local(_)
        ));
    }

    #[test]
    fn a_network_or_server_failure_keeps_what_was_typed_and_the_poll_going() {
        for failure in [Failure::NoConnection, Failure::Server] {
            assert!(failure.is_transient());
            assert!(!failure.clears_secrets());
            assert!(!failure.ends_flow(true));
            assert!(!failure.ends_flow(false));
        }
    }

    #[test]
    fn a_refusal_clears_secrets_and_ends_only_a_poll() {
        for status in [400, 401, 403, 404, 410] {
            let refusal = Failure::Backend {
                message: "no".to_owned(),
                status,
            };
            assert!(refusal.clears_secrets());
            assert!(!refusal.ends_flow(false));
            assert!(refusal.ends_flow(true), "{status}");
        }
    }

    #[test]
    fn a_server_error_with_a_message_keeps_the_poll_going() {
        for status in [408, 429, 500, 502, 503] {
            let later = Failure::of(&server_error(status));
            assert_eq!(
                later,
                Failure::Backend {
                    message: "Ошибка на сервере. Попробуйте позже.".to_owned(),
                    status,
                }
            );
            assert!(!later.ends_flow(true), "{status}");
            assert!(!later.ends_flow(false), "{status}");
            // A submit is told as before.
            assert!(later.clears_secrets());
        }
    }

    #[test]
    fn a_full_account_list_ends_the_flow() {
        let full = Failure::TooManyAccounts(3);
        assert!(full.clears_secrets());
        assert!(full.ends_flow(false));
        assert!(Failure::Local("disk".to_owned()).ends_flow(false));
    }
}
