//! The games the launcher is running, one registry for the screens to render:
//! who plays which server, each pair's Play phase and progress, the console
//! of every debug game and each result exactly once.
//!
//! The registry is headless. [`Games::subscribe`] is bumped only when a
//! phase, an end, a notice or the list changes, and for progress at most every
//! [`PROGRESS_INTERVAL`]; a running game's output does not wake it, the
//! console's own subscription does that.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until};
use uuid::Uuid;

use crate::accounts::ActiveAccount;
use crate::alt::AltWarning;
use crate::cancel::CancelToken;
use crate::download::Progress;
use crate::game::GameExit;
use crate::game_log::GameLog;
use crate::instance::{Instance, InstanceError, PlayEvents, PlayPhase, PlayRequest};

/// The shortest pause between two wakeups caused by progress alone.
pub const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// One game: a profile played by an account.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GameKey {
    pub profile_id: String,
    pub account: Uuid,
}

/// What a screen shows about one game.
#[derive(Clone)]
pub struct GameView {
    pub key: GameKey,
    pub profile_name: String,
    pub username: String,
    /// The last phase of the Play; of a finished one, the phase it ended in.
    pub phase: PlayPhase,
    pub progress: Progress,
    /// The console; only debug games have one.
    pub log: Option<GameLog>,
    /// Set once the Play has returned.
    pub end: Option<GameEnd>,
}

/// How a game ended.
#[derive(Debug, Clone)]
pub enum GameEnd {
    /// The game ran and exited, however it did.
    Exited(GameExit),
    /// The player cancelled before the game started.
    Cancelled,
    /// Play failed before or around the game.
    Failed(Arc<InstanceError>),
}

/// Something that happened to a game, to be told to the player once.
#[derive(Debug, Clone)]
pub enum GamesNotice {
    Ended { key: GameKey, end: GameEnd },
    AltWarning { key: GameKey, warning: AltWarning },
}

#[derive(Debug, thiserror::Error)]
pub enum GamesError {
    /// The pair's game has not ended yet.
    #[error("this account is already playing this profile")]
    AlreadyStarted,
}

struct Entry {
    key: GameKey,
    profile_name: String,
    username: String,
    phase: watch::Receiver<PlayPhase>,
    progress: watch::Receiver<Progress>,
    log: Option<GameLog>,
    end: Option<GameEnd>,
    cancel: CancelToken,
    stop: CancelToken,
    /// Becomes `true` when the Play has returned and its end is recorded.
    done: watch::Receiver<bool>,
}

impl Entry {
    fn view(&self) -> GameView {
        GameView {
            key: self.key.clone(),
            profile_name: self.profile_name.clone(),
            username: self.username.clone(),
            phase: *self.phase.borrow(),
            progress: *self.progress.borrow(),
            log: self.log.clone(),
            end: self.end.clone(),
        }
    }
}

#[derive(Default)]
struct State {
    /// In start order.
    entries: Vec<Entry>,
    notices: Vec<GamesNotice>,
}

struct Inner {
    instance: Arc<Instance>,
    state: Mutex<State>,
    changed: watch::Sender<u64>,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bump(&self) {
        self.changed.send_modify(|n| *n += 1);
    }
}

/// The registry of the games of one launcher. Cloning shares it.
#[derive(Clone)]
pub struct Games {
    inner: Arc<Inner>,
}

impl Games {
    pub fn new(instance: Arc<Instance>) -> Self {
        Self {
            inner: Arc::new(Inner {
                instance,
                state: Mutex::new(State::default()),
                changed: watch::channel(0).0,
            }),
        }
    }

    /// Starts Play for `account` on the runtime `rt`; it may be called from
    /// any thread. A key whose game has ended is replaced, with a fresh
    /// console; a debug game keeps the console in its entry, any other game's
    /// entry goes at its end.
    pub fn start(
        &self,
        rt: &Handle,
        account: ActiveAccount,
        req: PlayRequest,
        profile_name: String,
        debug: bool,
    ) -> Result<(), GamesError> {
        let key = GameKey {
            profile_id: req.profile_id.clone(),
            account: account.info().uuid,
        };
        let progress = watch::channel(Progress::default()).0;
        let phase = watch::channel(PlayPhase::default()).0;
        let (alt_tx, alt_rx) = mpsc::unbounded_channel();
        let (done_tx, done) = watch::channel(false);
        let events = PlayEvents {
            progress: progress.clone(),
            phase: phase.clone(),
            cancel: CancelToken::new(),
            log: debug.then(GameLog::new),
            stop: CancelToken::new(),
            alt_warnings: Some(alt_tx),
        };
        let entry = Entry {
            key: key.clone(),
            profile_name,
            username: account.info().username.clone(),
            phase: phase.subscribe(),
            progress: progress.subscribe(),
            log: events.log.clone(),
            end: None,
            cancel: events.cancel.clone(),
            stop: events.stop.clone(),
            done,
        };
        let watchers = Watchers {
            phase: phase.subscribe(),
            progress: progress.subscribe(),
            alt: alt_rx,
        };
        let mut state = self.inner.state();
        if let Some(at) = state.entries.iter().position(|e| e.key == key) {
            if state.entries[at].end.is_none() {
                return Err(GamesError::AlreadyStarted);
            }
            state.entries.remove(at);
        }
        state.entries.push(entry);
        rt.spawn(drive(
            Arc::clone(&self.inner),
            key,
            account,
            req,
            events,
            watchers,
            done_tx,
        ));
        drop(state);
        self.inner.bump();
        Ok(())
    }

    /// Cancels a Play that has not reached [`PlayPhase::Starting`]; no effect
    /// later.
    pub fn cancel(&self, key: &GameKey) {
        let state = self.inner.state();
        if let Some(entry) = running_entry(&state, key)
            && matches!(
                *entry.phase.borrow(),
                PlayPhase::Preparing
                    | PlayPhase::WaitingForLock
                    | PlayPhase::Checking
                    | PlayPhase::Downloading
            )
        {
            entry.cancel.cancel();
        }
    }

    /// Kills the game while it runs; no effect at any other time.
    pub fn stop(&self, key: &GameKey) {
        let state = self.inner.state();
        if let Some(entry) = running_entry(&state, key)
            && *entry.phase.borrow() == PlayPhase::Running
        {
            entry.stop.cancel();
        }
    }

    /// Drops the entry of a game that has ended, with its console.
    pub fn forget(&self, key: &GameKey) {
        let mut state = self.inner.state();
        let before = state.entries.len();
        state.entries.retain(|e| e.key != *key || e.end.is_none());
        let removed = state.entries.len() != before;
        drop(state);
        if removed {
            self.inner.bump();
        }
    }

    /// Every entry, in start order.
    pub fn snapshot(&self) -> Vec<GameView> {
        self.inner.state().entries.iter().map(Entry::view).collect()
    }

    /// Receives a new number whenever [`Games::snapshot`] or the notices
    /// changed.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.changed.subscribe()
    }

    /// The notices since the last call, oldest first.
    pub fn take_notices(&self) -> Vec<GamesNotice> {
        std::mem::take(&mut self.inner.state().notices)
    }

    /// Cancels or stops every game and returns when every Play has returned,
    /// its game session revoked.
    pub async fn stop_all(&self) {
        let mut waiting = Vec::new();
        {
            let state = self.inner.state();
            for entry in state.entries.iter().filter(|e| e.end.is_none()) {
                // Both tokens: a stop raised early kills the game right after
                // its spawn, so a Play that slips past the cancel still ends.
                entry.cancel.cancel();
                entry.stop.cancel();
                waiting.push(entry.done.clone());
            }
        }
        for mut done in waiting {
            // An error means the driver is gone, which is as good as done.
            let _ = done.wait_for(|finished| *finished).await;
        }
    }
}

fn running_entry<'a>(state: &'a State, key: &GameKey) -> Option<&'a Entry> {
    state
        .entries
        .iter()
        .find(|e| e.key == *key && e.end.is_none())
}

/// What the driver of one game listens to besides the Play itself.
struct Watchers {
    phase: watch::Receiver<PlayPhase>,
    progress: watch::Receiver<Progress>,
    alt: mpsc::UnboundedReceiver<AltWarning>,
}

/// Runs one Play, wakes the subscribers on its changes and records its end.
async fn drive(
    inner: Arc<Inner>,
    key: GameKey,
    account: ActiveAccount,
    req: PlayRequest,
    events: PlayEvents,
    mut watchers: Watchers,
    done: watch::Sender<bool>,
) {
    let play = inner.instance.play(&account, req, events);
    tokio::pin!(play);
    let (mut phase_open, mut progress_open, mut alt_open) = (true, true, true);
    // When progress last woke the subscribers, and when a held-back wakeup
    // is due.
    let mut last_progress: Option<Instant> = None;
    let mut due: Option<Instant> = None;
    let result = loop {
        tokio::select! {
            result = &mut play => break result,
            changed = watchers.phase.changed(), if phase_open => match changed {
                Ok(()) => inner.bump(),
                Err(_) => phase_open = false,
            },
            changed = watchers.progress.changed(), if progress_open => match changed {
                Ok(()) if due.is_none() => {
                    let now = Instant::now();
                    match last_progress.map(|at| at + PROGRESS_INTERVAL) {
                        Some(at) if at > now => due = Some(at),
                        _ => {
                            last_progress = Some(now);
                            inner.bump();
                        }
                    }
                }
                Ok(()) => {}
                Err(_) => progress_open = false,
            },
            () = sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                due = None;
                last_progress = Some(Instant::now());
                inner.bump();
            }
            warning = watchers.alt.recv(), if alt_open => match warning {
                Some(warning) => {
                    let notice = GamesNotice::AltWarning { key: key.clone(), warning };
                    inner.state().notices.push(notice);
                    inner.bump();
                }
                None => alt_open = false,
            },
        }
    };
    let end = match result {
        Ok(outcome) => GameEnd::Exited(outcome.exit),
        Err(InstanceError::Cancelled) => GameEnd::Cancelled,
        Err(error) => GameEnd::Failed(Arc::new(error)),
    };
    {
        let mut state = inner.state();
        // Warnings the select did not get to still come before the end.
        while let Ok(warning) = watchers.alt.try_recv() {
            state.notices.push(GamesNotice::AltWarning {
                key: key.clone(),
                warning,
            });
        }
        state.notices.push(GamesNotice::Ended {
            key: key.clone(),
            end: end.clone(),
        });
        if let Some(at) = state.entries.iter().position(|e| e.key == key) {
            if state.entries[at].log.is_some() {
                state.entries[at].end = Some(end);
            } else {
                state.entries.remove(at);
            }
        }
    }
    inner.bump();
    done.send_replace(true);
}
