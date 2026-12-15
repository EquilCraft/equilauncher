//! The life of the window and the process: closing, hiding to the tray and
//! coming back, quitting with games running (G9), a second start showing the
//! window, and the data directory moving under a running launcher.
//!
//! The model outlives the window. Hiding removes the window; showing opens a
//! new one from the model.

use std::collections::HashSet;
use std::rc::Rc;
use std::time::Duration;

use equil_core::data_dir::Layout;
use equil_core::games::{GameKey, GameView};
use equil_core::instance::PlayPhase;
use equil_core::single_instance::{CloseReply, Signal};
use futures::StreamExt as _;
use gpui::{App, Context, Entity, SharedString, Window};
use gpui_tokio::Tokio;
use uuid::Uuid;

use super::model::{CopySource, DialogSpec, LauncherModel, LoginReason, ModelAction, Route};
use crate::components::{ButtonKind, DialogContent, NoteKind};
use crate::frame::CloseHandler;
use crate::i18n::{Arg, Localizer, t};
use crate::icon::IconName;
use crate::screens::play::join_names;
use crate::screens::settings::MoveFlow;
use crate::tray::{
    self, AccountLine, AccountState, GameLine, MenuInput, MenuText, Setup, Tray, TrayEvent,
    TrayItem,
};

/// G9 names this many servers at most; with more it says "all running games".
const QUIT_NAMES_MAX: usize = 3;

/// What the tray shows and the model last handed it.
pub(super) struct TrayState {
    tray: Tray,
    /// Whether a tray host shows the icon; false from `Gone` until `Back`.
    host: bool,
    text: MenuText,
    /// The menu on screen; a rebuild that changes nothing is not sent.
    shown: Vec<TrayItem>,
}

/// Keeps the model alive while no window shows it: the window's own
/// references go when it is hidden. The task never finishes and never wakes.
pub(super) fn keep_alive(model: &Entity<LauncherModel>, cx: &mut App) {
    let model = model.clone();
    cx.spawn(async move |_| {
        let _held = model;
        std::future::pending::<()>().await;
    })
    .detach();
}

/// How long the launcher lets the answer to `close-for-update` out before it
/// quits.
const REPLY_GRACE: Duration = Duration::from_millis(200);

/// The launcher cannot close for an update while a game is not over (which
/// includes a Play under way) or a data move runs.
fn busy(game_unfinished: bool, moving: bool) -> bool {
    game_unfinished || moving
}

/// A game whose process runs.
fn is_running(game: &GameView) -> bool {
    game.end.is_none() && game.phase == PlayPhase::Running
}

/// The games that run now.
fn running_keys(games: &[GameView]) -> HashSet<GameKey> {
    games
        .iter()
        .filter(|game| is_running(game))
        .map(|game| game.key.clone())
        .collect()
}

/// The servers with a game running, in start order, each with its players.
fn running_servers(games: &[GameView]) -> Vec<GameLine> {
    let mut servers: Vec<(&str, GameLine)> = Vec::new();
    for game in games.iter().filter(|game| is_running(game)) {
        let id = game.key.profile_id.as_str();
        match servers.iter_mut().find(|(known, _)| *known == id) {
            Some((_, line)) => line.players.push(game.username.clone()),
            None => servers.push((
                id,
                GameLine {
                    server: game.profile_name.clone(),
                    players: vec![game.username.clone()],
                },
            )),
        }
    }
    servers.into_iter().map(|(_, line)| line).collect()
}

/// What the window does after the games changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowStep {
    /// A game started: hide the window.
    HideForGame,
    /// The last game ended and the window was hidden for a game.
    ShowBack,
    Keep,
}

/// `started`: a game reached Running just now. `any_running`: a game runs
/// now. `hide_on`: the launcher can hide (see `can_hide`). `hidden_for_game`:
/// the window is hidden because a game started.
fn window_step(
    started: bool,
    any_running: bool,
    hide_on: bool,
    hidden_for_game: bool,
) -> WindowStep {
    if started && hide_on {
        WindowStep::HideForGame
    } else if !any_running && hidden_for_game {
        WindowStep::ShowBack
    } else {
        WindowStep::Keep
    }
}

/// Whether the launcher can hide to the tray: debug mode, which shows the
/// game logs, is off and a host shows the icon. `tray_host`: `None` without
/// a tray, else whether a host shows its icon.
fn can_hide(debug: bool, tray_host: Option<bool>) -> bool {
    !debug && tray_host == Some(true)
}

/// Whether the close button hides the window instead of quitting: only while
/// a game process runs, which the launcher stays for. With none it quits; a
/// Play under way is stopped.
fn closes_to_tray(debug: bool, tray_host: Option<bool>, game_runs: bool) -> bool {
    game_runs && can_hide(debug, tray_host)
}

/// Whether a tray host shows the icon after `event`.
fn host_after(host: bool, event: TrayEvent) -> bool {
    match event {
        TrayEvent::Gone => false,
        TrayEvent::Back => true,
        TrayEvent::Open | TrayEvent::Switch(_) | TrayEvent::Quit => host,
    }
}

/// The body of G9: the servers whose games close, up to three, else "all
/// running games".
fn quit_body(localizer: &Localizer, servers: &[String]) -> SharedString {
    let (names, count) = if servers.len() <= QUIT_NAMES_MAX {
        let quoted: Vec<String> = servers
            .iter()
            .map(|name| {
                localizer
                    .get_args("tray-quoted", &[("name", Arg::from(name.as_str()))])
                    .to_string()
            })
            .collect();
        let and = localizer.get("play-and");
        (join_names(&quoted, &and), servers.len())
    } else {
        (localizer.get("tray-quit-all").to_string(), 0)
    };
    localizer.get_args(
        "tray-quit-body",
        &[
            ("count", Arg::Num(i64::try_from(count).unwrap_or(0))),
            ("names", Arg::from(names)),
        ],
    )
}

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
            match signal {
                Signal::Show => {
                    if model.update(cx, |model, cx| model.show_window(cx)).is_err() {
                        break;
                    }
                }
                Signal::CheckFinished => {
                    if model
                        .update(cx, |model, cx| model.on_check_finished(cx))
                        .is_err()
                    {
                        break;
                    }
                }
                Signal::CloseForUpdate(reply) => {
                    // A dropped reply reads as busy.
                    if model
                        .update(cx, |model, cx| model.close_for_update(reply, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        }
    })
    .detach();
}

/// Puts the icon up and follows what the player does in it. Without a tray
/// (no host, no bus) the launcher warns once and hiding stays off.
pub(super) fn start_tray(model: &Entity<LauncherModel>, cx: &mut App) {
    let (config, input) = {
        let model = model.read(cx);
        let text = menu_text(cx);
        (
            Rc::clone(&model.config),
            MenuInput {
                text,
                games: Vec::new(),
                accounts: model.account_lines(),
            },
        )
    };
    let pictures = tray::icon_pictures(&config.branding, cx);
    let (events, mut received) = futures::channel::mpsc::unbounded();
    let items = tray::menu(&input);
    let started = Tray::start(
        cx,
        Setup {
            name: config.project_name.clone(),
            icons: tray::decode_icons(&pictures),
            text: input.text.clone(),
            items: items.clone(),
            events,
        },
    );
    let weak = model.downgrade();
    cx.observe(model, |model, cx| {
        model.update(cx, |model, _| model.sync_tray());
    })
    .detach();
    cx.spawn(async move |cx| {
        match started.await {
            Ok(tray) => {
                let state = TrayState {
                    tray,
                    host: true,
                    text: input.text,
                    shown: items,
                };
                let alive = weak.update(cx, |model, _| {
                    model.tray = Some(state);
                    model.sync_tray();
                });
                if alive.is_err() {
                    return;
                }
            }
            Err(error) => {
                tracing::warn!("no tray icon, so the window close button quits: {error}");
                return;
            }
        }
        while let Some(event) = received.next().await {
            let alive = weak.update(cx, |model, cx| model.on_tray_event(event, cx));
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
}

/// The words of the tray menu in the UI language.
fn menu_text(cx: &App) -> MenuText {
    let word = |id: &str| t(cx, id).to_string();
    MenuText {
        games_header: word("tray-games"),
        open: word("tray-open"),
        accounts: word("tray-accounts"),
        quit: word("tray-quit"),
        quit_ask: word("tray-quit-ask"),
        playing: word("tray-playing"),
        needs_login: word("tray-needs-login"),
    }
}

impl LauncherModel {
    /// The player closed the window: while a game runs it hides to the tray
    /// unless debug mode is on, when a tray host shows the icon; else the
    /// launcher quits.
    pub fn request_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let game_runs = self.games.iter().any(is_running);
        if closes_to_tray(self.settings.debug, self.tray_host(), game_runs) {
            // The player's own close: nothing brings the window back by itself.
            self.hidden_for_game = false;
            self.window = None;
            window.remove_window();
            self.login_follow_poll(cx);
        } else {
            self.request_quit(cx);
        }
    }

    /// Quits. With games running the player is asked first (G9), and the
    /// dialog's confirmation stops them, revokes their sessions and quits.
    pub fn request_quit(&mut self, cx: &mut Context<Self>) {
        if self.quit_task.is_some() {
            return;
        }
        let servers: Vec<String> = running_servers(&self.games)
            .into_iter()
            .map(|line| line.server)
            .collect();
        if servers.is_empty() {
            if self.games.iter().any(|game| game.end.is_none()) {
                // A Play that has not reached the game yet: end it cleanly.
                self.quit_after_stopping(cx);
            } else {
                cx.quit();
            }
            return;
        }
        // The question is asked in the window, which may be hidden.
        self.show_window(cx);
        let spec = self.quit_dialog(&servers, cx);
        if !self
            .dialogs
            .iter()
            .any(|dialog| dialog.spec.content == spec.content)
        {
            self.show_dialog(spec, cx);
        }
    }

    /// The prestarter wants the launcher gone so it can update it: only when
    /// nothing would be lost. A game that is not over (a Play under way
    /// included) or a data move makes the launcher busy.
    pub(super) fn close_for_update(&mut self, reply: CloseReply, cx: &mut Context<Self>) {
        let moving = self.settings_ui.move_flow != MoveFlow::Idle;
        if busy(self.game_running(), moving) || self.quit_task.is_some() {
            reply.answer(false);
            return;
        }
        reply.answer(true);
        // The answer is written by the listener on the runtime, which the
        // quit takes down: give it a moment to leave.
        self.quit_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REPLY_GRACE).await;
            this.update(cx, |_, cx| cx.quit()).ok();
        }));
    }

    /// G9.
    fn quit_dialog(&self, servers: &[String], cx: &App) -> DialogSpec {
        let body = match cx.try_global::<Localizer>() {
            Some(localizer) => quit_body(localizer, servers),
            None => SharedString::from("tray-quit-body"),
        };
        let confirm: ModelAction = Rc::new(|model, cx| model.quit_after_stopping(cx));
        DialogSpec {
            content: DialogContent {
                icon: Some((IconName::AlertTriangle, NoteKind::Warning)),
                title: t(cx, "tray-quit-title"),
                body: vec![body],
                pairs: Vec::new(),
                contacts: None,
                details: None,
                buttons: vec![
                    (t(cx, "tray-quit-cancel"), ButtonKind::Ghost),
                    (t(cx, "tray-quit-confirm"), ButtonKind::Danger),
                ],
            },
            copy: CopySource::None,
            actions: vec![None, Some(confirm)],
        }
    }

    /// Stops every game, waits until their sessions are revoked, then quits.
    fn quit_after_stopping(&mut self, cx: &mut Context<Self>) {
        let Some(games) = self.core.as_ref().map(|core| core.games.clone()) else {
            cx.quit();
            return;
        };
        let stopped = Tokio::spawn(cx, async move { games.stop_all().await });
        self.quit_task = Some(cx.spawn(async move |this, cx| {
            // Whatever came of it, the launcher goes.
            let _ = stopped.await;
            this.update(cx, |_, cx| cx.quit()).ok();
        }));
    }

    /// Brings the window to the front, opening it again when it was hidden.
    /// A game's window is never touched.
    pub fn show_window(&mut self, cx: &mut Context<Self>) {
        self.hidden_for_game = false;
        if let Some(window) = self.window {
            window
                .update(cx, |_, window, _| window.activate_window())
                .ok();
            return;
        }
        // The new window reads the model, which is being updated now.
        let model = cx.entity();
        cx.defer(move |cx| {
            if model.read(cx).window.is_some() {
                return;
            }
            if let Err(error) = super::open_main_window(&model, cx) {
                tracing::warn!("cannot open the launcher window: {error}");
            }
        });
    }

    /// `None` without a tray, else whether a host shows its icon.
    fn tray_host(&self) -> Option<bool> {
        self.tray.as_ref().map(|state| state.host)
    }

    /// Whether a game starting hides the window.
    fn hides_to_tray(&self) -> bool {
        can_hide(self.settings.debug, self.tray_host())
    }

    /// Hides the window because a game started, if it is on screen.
    fn hide_for_game(&mut self, cx: &mut Context<Self>) {
        if let Some(window) = self.window.take() {
            window
                .update(cx, |_, window, _| window.remove_window())
                .ok();
            self.hidden_for_game = true;
            self.login_follow_poll(cx);
        }
    }

    /// The games changed: a new one hides the window, the end of the last one
    /// brings it back.
    pub(super) fn follow_games_in_window(&mut self, cx: &mut Context<Self>) {
        let running = running_keys(&self.games);
        let started = running.iter().any(|key| !self.running.contains(key));
        let step = window_step(
            started,
            !running.is_empty(),
            self.hides_to_tray(),
            self.hidden_for_game,
        );
        self.running = running;
        match step {
            WindowStep::HideForGame => self.hide_for_game(cx),
            WindowStep::ShowBack => self.show_window(cx),
            WindowStep::Keep => {}
        }
    }

    /// The account rows of the tray menu.
    pub(super) fn account_lines(&self) -> Vec<AccountLine> {
        let current = self.current.as_ref().map(|account| account.info().uuid);
        self.accounts
            .iter()
            .map(|row| {
                let uuid = row.info.uuid;
                let playing = self
                    .games
                    .iter()
                    .any(|game| is_running(game) && game.key.account == uuid);
                let state = if row.needs_login {
                    AccountState::NeedsLogin
                } else if playing {
                    AccountState::Playing
                } else {
                    AccountState::Idle
                };
                AccountLine {
                    uuid,
                    name: row.info.username.clone(),
                    state,
                    current: current == Some(uuid),
                }
            })
            .collect()
    }

    /// Sends the tray the menu for the current accounts and games, if it
    /// changed.
    pub(super) fn sync_tray(&mut self) {
        let Some(state) = &self.tray else {
            return;
        };
        let input = MenuInput {
            text: state.text.clone(),
            games: running_servers(&self.games),
            accounts: self.account_lines(),
        };
        let items = tray::menu(&input);
        if let Some(state) = &mut self.tray
            && state.shown != items
        {
            state.tray.set_menu(items.clone());
            state.shown = items;
        }
    }

    /// The player chose something in the tray.
    fn on_tray_event(&mut self, event: TrayEvent, cx: &mut Context<Self>) {
        match event {
            TrayEvent::Open => self.show_window(cx),
            TrayEvent::Quit => self.request_quit(cx),
            TrayEvent::Switch(uuid) => self.switch_from_tray(uuid, cx),
            TrayEvent::Gone => {
                tracing::warn!("the tray host went away; the window close button quits");
                if let Some(state) = &mut self.tray {
                    state.host = host_after(state.host, event);
                }
                if self.window.is_none() {
                    self.show_window(cx);
                }
            }
            TrayEvent::Back => {
                tracing::info!("the tray host is back; the launcher hides to it again");
                if let Some(state) = &mut self.tray {
                    state.host = host_after(state.host, event);
                    // The host forgot the menu: send it again.
                    state.shown.clear();
                }
                self.sync_tray();
            }
        }
    }

    /// An account of the tray's group: switch to it, or ask for its login.
    fn switch_from_tray(&mut self, uuid: Uuid, cx: &mut Context<Self>) {
        let needs_login = self
            .accounts
            .iter()
            .find(|row| row.info.uuid == uuid)
            .map(|row| row.needs_login);
        match needs_login {
            Some(true) => {
                self.show_window(cx);
                self.set_route(Route::Login(LoginReason::SessionEnded(uuid)), cx);
            }
            Some(false) if self.current.as_ref().map(|a| a.info().uuid) != Some(uuid) => {
                self.switch_account(uuid, cx);
            }
            _ => {}
        }
        // A native check item flips by itself when clicked: put the menu back
        // as the model says, so exactly the account in use is checked.
        if let Some(state) = &mut self.tray {
            state.shown.clear();
        }
        self.sync_tray();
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
        for row in self.accounts.drain(..) {
            self.heads.forget(row.info.uuid, cx);
        }
        self.profiles.clear();
        self.selected = None;
        self.games.clear();
        self.load_settings();
        self.overlay = None;
        self.route = Route::Starting;
        cx.notify();
        self.start(cx);
    }
}

#[cfg(test)]
mod tests {
    use equil_core::download::Progress;
    use equil_core::games::GameEnd;

    use super::*;
    use crate::i18n::Lang;

    #[test]
    fn the_launcher_is_busy_with_an_unfinished_game_or_a_move() {
        assert!(!busy(false, false));
        assert!(busy(true, false), "a game or a Play under way");
        assert!(busy(false, true), "a data move");
        assert!(busy(true, true));
    }

    fn game(profile: &str, name: &str, user: &str, phase: PlayPhase, ended: bool) -> GameView {
        GameView {
            key: GameKey {
                profile_id: profile.to_owned(),
                account: Uuid::from_u128(user.len() as u128),
            },
            profile_name: name.to_owned(),
            username: user.to_owned(),
            phase,
            progress: Progress::default(),
            log: None,
            end: ended.then_some(GameEnd::Cancelled),
        }
    }

    fn running(profile: &str, name: &str, user: &str) -> GameView {
        game(profile, name, user, PlayPhase::Running, false)
    }

    fn servers(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn only_a_game_with_a_running_process_counts() {
        let games = [
            running("survival", "Выживание", "Steve"),
            game(
                "survival",
                "Выживание",
                "Alex",
                PlayPhase::Downloading,
                false,
            ),
            game(
                "industrial",
                "Индустриальный",
                "Nox",
                PlayPhase::Running,
                true,
            ),
        ];
        assert_eq!(running_keys(&games).len(), 1);
        assert_eq!(
            running_servers(&games),
            [GameLine {
                server: "Выживание".to_owned(),
                players: vec!["Steve".to_owned()],
            }]
        );
    }

    #[test]
    fn players_are_listed_under_their_server_in_start_order() {
        let games = [
            running("survival", "Выживание", "Steve"),
            running("industrial", "Индустриальный", "Steve"),
            running("survival", "Выживание", "Alex"),
        ];
        let lines = running_servers(&games);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].server, "Выживание");
        assert_eq!(lines[0].players, ["Steve", "Alex"]);
        assert_eq!(lines[1].server, "Индустриальный");
        assert_eq!(lines[1].players, ["Steve"]);
    }

    #[test]
    fn a_game_starting_hides_the_window_only_when_it_can_hide() {
        assert_eq!(
            window_step(true, true, true, false),
            WindowStep::HideForGame
        );
        assert_eq!(window_step(true, true, false, false), WindowStep::Keep);
    }

    #[test]
    fn the_last_game_ending_brings_back_a_window_hidden_for_a_game() {
        assert_eq!(window_step(false, false, true, true), WindowStep::ShowBack);
        // Still a game running: stays hidden.
        assert_eq!(window_step(false, true, true, true), WindowStep::Keep);
        // The player closed the window themselves: it stays closed.
        assert_eq!(window_step(false, false, true, false), WindowStep::Keep);
        // It comes back even if debug mode was switched on meanwhile.
        assert_eq!(window_step(false, false, false, true), WindowStep::ShowBack);
    }

    #[test]
    fn another_game_starting_hides_the_window_again() {
        // A second game while the window is already hidden for a game.
        assert_eq!(window_step(true, true, true, true), WindowStep::HideForGame);
    }

    #[test]
    fn hiding_needs_a_tray_with_a_host() {
        assert!(can_hide(false, Some(true)));
        assert!(!can_hide(false, Some(false)));
        assert!(!can_hide(false, None));
    }

    #[test]
    fn debug_mode_keeps_the_launcher_on_screen() {
        assert!(!can_hide(true, Some(true)));
        assert!(!closes_to_tray(true, Some(true), true));
    }

    #[test]
    fn closing_hides_only_while_a_game_runs() {
        assert!(closes_to_tray(false, Some(true), true));
        assert!(!closes_to_tray(false, Some(false), true));
        assert!(!closes_to_tray(false, None, true));
    }

    #[test]
    fn closing_with_no_game_running_quits() {
        assert!(!closes_to_tray(false, Some(true), false));
    }

    #[test]
    fn a_play_under_way_does_not_keep_the_launcher_in_the_tray() {
        for phase in [
            PlayPhase::Preparing,
            PlayPhase::WaitingForLock,
            PlayPhase::Checking,
            PlayPhase::Downloading,
            PlayPhase::Starting,
        ] {
            let games = [game("survival", "Выживание", "Steve", phase, false)];
            let game_runs = games.iter().any(is_running);
            assert!(!closes_to_tray(false, Some(true), game_runs), "{phase:?}");
        }
        let games = [running("survival", "Выживание", "Steve")];
        assert!(closes_to_tray(
            false,
            Some(true),
            games.iter().any(is_running)
        ));
    }

    #[test]
    fn the_host_is_gone_until_it_is_back() {
        let uuid = Uuid::from_u128(1);
        let mut host = true;
        host = host_after(host, TrayEvent::Gone);
        assert!(!host);
        assert!(!can_hide(false, Some(host)));
        // Clicks do not bring the host back.
        for event in [TrayEvent::Open, TrayEvent::Switch(uuid), TrayEvent::Quit] {
            assert!(!host_after(host, event));
        }
        host = host_after(host, TrayEvent::Back);
        assert!(host);
        assert!(can_hide(false, Some(host)));
        assert!(host_after(true, TrayEvent::Open));
    }

    fn body(lang: Lang, names: &[&str]) -> String {
        quit_body(&Localizer::new(lang), &servers(names)).to_string()
    }

    #[test]
    fn g9_names_one_server() {
        assert_eq!(
            body(Lang::Ru, &["Выживание"]),
            "Если выйти из лаунчера, «Выживание» тоже закроется."
        );
    }

    #[test]
    fn g9_names_up_to_three_servers() {
        assert_eq!(
            body(Lang::Ru, &["Выживание", "Индустриальный"]),
            "Если выйти из лаунчера, «Выживание» и «Индустриальный» тоже закроются."
        );
        assert_eq!(
            body(Lang::Ru, &["А", "Б", "В"]),
            "Если выйти из лаунчера, «А», «Б» и «В» тоже закроются."
        );
    }

    #[test]
    fn g9_says_all_games_from_four_servers() {
        assert_eq!(
            body(Lang::Ru, &["А", "Б", "В", "Г"]),
            "Если выйти из лаунчера, все запущенные игры тоже закроются."
        );
        assert_eq!(
            body(Lang::En, &["A", "B", "C", "D"]),
            "If you quit the launcher, all running games will close too."
        );
    }

    #[test]
    fn g9_has_its_title_and_confirmation_in_russian() {
        let localizer = Localizer::new(Lang::Ru);
        assert_eq!(localizer.get("tray-quit-title"), "Игры ещё запущены");
        assert_eq!(localizer.get("tray-quit-confirm"), "Выйти и закрыть игры");
    }
}
