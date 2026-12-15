//! Login and the add-account modal (B2-B7, C4): one renderer for every step
//! the backend sends. [`LoginState`] holds the flow between frames, `flow`
//! drives it on the model, `view` draws it and `rules` holds the pure parts.

mod flow;
mod rules;
mod view;

use std::sync::Arc;

use equil_api::wire::{FieldKind, Step};
use equil_core::accounts::LoginFlow;
use gpui::{Entity, SharedString, Subscription, Task};

use crate::app::LoginReason;
use crate::text::input::TextInput;
use crate::text::selection::SelectionArea;

pub use view::{render, render_add_account};

/// Where the steps are drawn: a card on the login screen, or the modal of the
/// account switcher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Host {
    Route(LoginReason),
    Modal,
}

/// One field of the step on screen.
struct FieldInput {
    id: String,
    kind: FieldKind,
    label: SharedString,
    input: Entity<TextInput>,
}

/// What the login steps need between frames.
#[derive(Default)]
pub struct LoginState {
    /// Where the flow runs; `None` while no login is on screen.
    host: Option<Host>,
    flow: Option<Arc<tokio::sync::Mutex<LoginFlow>>>,
    /// The step on screen; `None` until the backend answered the first call.
    step: Option<Step>,
    /// How many steps this flow has shown, the one on screen included.
    step_number: usize,
    inputs: Vec<FieldInput>,
    /// A start, a submit or the final account call is in flight: the inputs are
    /// locked and the button spins.
    busy: bool,
    /// A poll is in flight; the next one waits for its answer.
    polling: bool,
    /// Polls in a row that failed in a way that may pass, such as without a
    /// connection; the next poll waits longer for each.
    poll_failures: u32,
    /// The flow cannot go on by itself: only "Начать заново" is left.
    ended: bool,
    /// The backend's refusal, or what else went wrong, above the button.
    message: Option<SharedString>,
    /// Answers of an earlier flow are ignored: this grows with every flow.
    generation: u64,
    /// Grows when a step is shown, a submit starts and the flow is done: the
    /// answer of a poll sent before is stale and ignored.
    turn: u64,
    poll_task: Option<Task<()>>,
    area: Option<Entity<SelectionArea>>,
    /// The field to focus when it is next drawn.
    focus: Option<usize>,
    /// The inputs' Enter.
    input_events: Vec<Subscription>,
    /// Ends the flow when its screen is left, whichever way.
    watch: Option<Subscription>,
}

impl LoginState {
    /// The selection area Ctrl+A acts on while this screen is on top.
    pub fn area(&self) -> Option<Entity<SelectionArea>> {
        self.area.clone()
    }
}

#[cfg(test)]
mod tests {
    use crate::i18n::{Lang, Localizer};

    /// Every string the login draws, in both languages.
    const IDS: [&str; 12] = [
        "login-continue",
        "login-cancel",
        "login-back",
        "login-start-over",
        "login-connecting",
        "login-external-opened",
        "login-waiting",
        "login-external-reopen",
        "login-too-many",
        "login-no-connection",
        "login-server-error",
        "login-failed",
    ];

    #[test]
    fn every_string_of_the_login_exists_in_both_languages() {
        for lang in [Lang::En, Lang::Ru] {
            let strings = Localizer::new(lang);
            for id in IDS {
                assert!(strings.has(id), "{id} is missing in {}", lang.code());
            }
        }
    }
}
