//! The launcher's state in one GPUI entity, and the parts of it every screen
//! shares: routes, notices, dialogs, overlays, settings and the core.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use equil_api::client::{ApiClient, ClientError};
use equil_api::wire::{Meta, ProfileInfo};
use equil_core::accounts::{
    AccountInfo, Accounts, AccountsError, ActiveAccount, SecretBackend, SecretStore,
    open_secret_store,
};
use equil_core::config::CoreConfig;
use equil_core::data_dir::{self, InstanceLock, Layout};
use equil_core::games::{GameKey, GameView, Games};
use equil_core::instance::Instance;
use equil_core::prestarter::PrestarterUpdate;
use equil_core::settings::{self, RamBounds, Settings};
use equil_core::skins::Skins;
use equil_core::sync::last_contacts;
use equil_format::contacts::Contacts;
use equil_format::platform::Platform;
use gpui::{
    App, AppContext as _, ClipboardItem, Context, Entity, SharedString, Task, WindowHandle,
};
use uuid::Uuid;

use super::heads::HeadCache;
use super::lifecycle::TrayState;
use super::{AppConfig, Mode, Root};
use crate::components::{DialogContent, NoteKind};
use crate::console::log_text;
use crate::i18n::t;
use crate::plugin::launch_hooks;
use crate::screens::accounts::AccountsState;
use crate::screens::demo::DemoState;
use crate::screens::login::LoginState;
use crate::screens::logs::LogsState;
use crate::screens::main_screen::MainState;
use crate::screens::play::PlayState;
use crate::screens::settings::SettingsState;
use crate::screens::start::StartState;
use crate::text::selection::SelectionArea;

/// What the headless core hands the UI once it is connected.
pub struct Core {
    pub instance: Arc<Instance>,
    pub api: ApiClient,
    pub accounts: Accounts,
    pub games: Games,
    pub skins: Arc<Skins>,
}

/// An account in the list, with whether its saved session is known to be dead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub info: AccountInfo,
    pub needs_login: bool,
}

/// Which screen fills the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// The splash (B1) while the backend is asked.
    Starting,
    /// The demo build asks for the backend URL (J1).
    DemoSetup,
    Login(LoginReason),
    StartFailed(StartError),
    Main,
    /// The logs view; it replaces the whole window.
    Logs,
    /// A screen of a plugin, named by the plugin. Without a plugin that draws
    /// it, the main screen shows.
    Plugin(SharedString),
}

impl Route {
    /// Whether the main screen is the base of the window: the overlays and the
    /// add-account modal sit on it. A plugin route counts, as the main screen
    /// shows when no plugin draws it.
    pub fn shows_main(&self) -> bool {
        matches!(self, Route::Main | Route::Plugin(_))
    }
}

/// Why the login is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginReason {
    /// There is no account yet.
    NoAccount,
    /// The saved session of this account ended (B7).
    SessionEnded(Uuid),
}

/// A start error (G1-G3, J3): what went wrong and what the admin can be asked.
#[derive(Debug, Clone, PartialEq)]
pub struct StartError {
    pub kind: StartErrorKind,
    /// The contact lines of the last verified manifest; empty before the first.
    pub contacts: Contacts,
    /// The technical text under "Details".
    pub details: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartErrorKind {
    NoConnection,
    /// The backend refused, with this message, shown verbatim.
    Refused(String),
    Server,
    /// The backend's signing key is not the pinned one (demo build).
    KeyChanged,
}

impl StartError {
    /// What a failed backend call means to the player.
    pub fn from_client(error: &ClientError, contacts: Contacts) -> Self {
        let (kind, details) = match error {
            ClientError::Network(_) => (StartErrorKind::NoConnection, Some(error.to_string())),
            ClientError::Api { message, .. } => (StartErrorKind::Refused(message.clone()), None),
            ClientError::Status { status } => (
                StartErrorKind::Server,
                Some(format!("HTTP status {status}")),
            ),
            ClientError::Decode(_) | ClientError::SpecMismatch { .. } | ClientError::Url(_) => {
                (StartErrorKind::Server, Some(error.to_string()))
            }
        };
        Self {
            kind,
            contacts,
            details,
        }
    }

    /// What a failed account call means to the player.
    pub fn from_accounts(error: &AccountsError, contacts: Contacts) -> Self {
        match error {
            AccountsError::Api(error) => Self::from_client(error, contacts),
            other => Self {
                kind: StartErrorKind::Server,
                contacts,
                details: Some(other.to_string()),
            },
        }
    }

    /// A failure of the launcher's own setup.
    fn local(details: String, contacts: Contacts) -> Self {
        Self {
            kind: StartErrorKind::Server,
            contacts,
            details: Some(details),
        }
    }
}

/// A panel over the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overlay {
    /// The account popover under the chip.
    Accounts,
    /// The login steps in a modal.
    AddAccount,
    Settings,
}

/// Something to do to the model: a button of a banner or a dialog.
pub type ModelAction = Rc<dyn Fn(&mut LauncherModel, &mut Context<LauncherModel>)>;

/// A banner at the top of the content.
#[derive(Clone)]
pub struct Notice {
    /// Grows with every notice and is never reused.
    pub id: u64,
    pub kind: NoteKind,
    pub text: SharedString,
    pub action: Option<(SharedString, ModelAction)>,
}

/// Which log a dialog's "Copy" puts on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopySource {
    /// The launcher's own log of this run.
    RunLog,
    /// The console of a game.
    GameLog(GameKey),
    None,
}

/// A dialog to show.
#[derive(Clone)]
pub struct DialogSpec {
    pub content: DialogContent,
    pub copy: CopySource,
    /// One per button of `content`; a button closes its dialog first.
    pub actions: Vec<Option<ModelAction>>,
}

/// A dialog on screen.
pub struct Dialog {
    pub spec: DialogSpec,
    /// Selection of the texts of this dialog alone.
    pub area: Entity<SelectionArea>,
    pub details_open: bool,
}

/// The view that Ctrl+A selects in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectTarget {
    Dialog,
    Accounts,
    AddAccount,
    Settings,
    Logs,
    Start,
    Demo,
    Login,
    Main,
    /// No view of ours. [`select_target`] no longer returns it: a route no
    /// plugin draws shows the main screen, which is [`SelectTarget::Main`].
    /// A screen a plugin does draw is told apart by
    /// [`LauncherModel::select_all_area`], which gives no area for it.
    Nothing,
}

/// Ctrl+A acts on the top dialog, else the overlay, else the logs, else the
/// main content of the route. A [`Route::Plugin`] shows the main screen unless
/// a plugin draws it, so it gives [`SelectTarget::Main`] here;
/// [`LauncherModel::select_all_area`] knows whether a plugin does.
pub fn select_target(has_dialog: bool, overlay: Option<Overlay>, route: &Route) -> SelectTarget {
    if has_dialog {
        return SelectTarget::Dialog;
    }
    match overlay {
        Some(Overlay::Accounts) => return SelectTarget::Accounts,
        Some(Overlay::AddAccount) => return SelectTarget::AddAccount,
        Some(Overlay::Settings) => return SelectTarget::Settings,
        None => {}
    }
    match route {
        Route::Logs => SelectTarget::Logs,
        Route::Starting | Route::StartFailed(_) => SelectTarget::Start,
        Route::DemoSetup => SelectTarget::Demo,
        Route::Login(_) => SelectTarget::Login,
        Route::Main | Route::Plugin(_) => SelectTarget::Main,
    }
}

/// Appends a notice with the next id. The id grows even after notices are
/// dismissed, so a stale click can never hit a newer notice.
pub(super) fn push_into(
    notices: &mut Vec<Notice>,
    next_id: &mut u64,
    kind: NoteKind,
    text: SharedString,
    action: Option<(SharedString, ModelAction)>,
) -> u64 {
    let id = *next_id;
    *next_id += 1;
    notices.push(Notice {
        id,
        kind,
        text,
        action,
    });
    id
}

/// Play may start once the prestarter's check is over, which is when it says
/// so or when it is gone. Without a prestarter there is nothing to wait for.
pub(super) fn update_ready(has_prestarter: bool, check_finished: bool, exited: bool) -> bool {
    !has_prestarter || check_finished || exited
}

/// All the state of the launcher.
pub struct LauncherModel {
    pub config: Rc<AppConfig>,
    /// The default data directory, which holds the locks and the pointer.
    pub default_root: PathBuf,
    pub layout: Layout,
    /// Held while this launcher lives; a data move takes it out meanwhile.
    pub instance_lock: Option<InstanceLock>,
    pub route: Route,
    pub core: Option<Core>,
    pub meta: Option<Meta>,
    pub accounts: Vec<AccountRow>,
    pub current: Option<ActiveAccount>,
    pub profiles: Vec<ProfileInfo>,
    /// The id of the server shown.
    pub selected: Option<String>,
    pub games: Vec<GameView>,
    pub settings: Settings,
    pub ram: RamBounds,
    /// The prestarter's check has finished (or there is no prestarter).
    pub update_ready: bool,
    /// The prestarter said `check-finished`.
    pub(super) check_finished: bool,
    /// The prestarter has let go of its lock.
    pub(super) prestarter_exited: bool,
    pub notices: Vec<Notice>,
    pub dialogs: Vec<Dialog>,
    pub overlay: Option<Overlay>,
    pub window: Option<WindowHandle<Root>>,
    /// Whether a plugin drew the screen of the last frame. Set by `Root` at
    /// every render; Ctrl+A on such a screen is left to the app-wide handler.
    pub(crate) plugin_screen: Cell<bool>,

    pub start: StartState,
    pub demo: DemoState,
    pub login: LoginState,
    pub main: MainState,
    pub play: PlayState,
    pub accounts_ui: AccountsState,
    pub logs: LogsState,
    pub settings_ui: SettingsState,

    pub(super) heads: HeadCache,
    pub(super) next_notice_id: u64,
    /// The banner of each ended session that is still shown, by account.
    pub(super) session_notices: std::collections::HashMap<Uuid, u64>,
    pub(super) games_task: Option<Task<()>>,
    pub(super) update_task: Option<Task<()>>,
    pub(super) account_task: Option<Task<()>>,
    pub(super) profiles_task: Option<Task<()>>,
    pub(super) save_task: Option<Task<()>>,
    /// The tray icon, once it is up; none means hiding is off.
    pub(super) tray: Option<TrayState>,
    /// The window is hidden because a game started; it returns with the last.
    pub(super) hidden_for_game: bool,
    /// The games whose process runs, as the window last saw them.
    pub(super) running: HashSet<GameKey>,
    /// The quit that waits for the games to stop.
    pub(super) quit_task: Option<Task<()>>,
}

impl LauncherModel {
    /// Resolves the data directory, takes its lock and builds the model. Fails
    /// when the directory cannot be used.
    pub fn create(config: Rc<AppConfig>, cx: &mut App) -> anyhow::Result<Entity<Self>> {
        let default_root = data_dir::default_root(&config.project_name)?;
        Self::create_at(config, default_root, cx)
    }

    /// [`Self::create`] on a given default data directory.
    pub(crate) fn create_at(
        config: Rc<AppConfig>,
        default_root: PathBuf,
        cx: &mut App,
    ) -> anyhow::Result<Entity<Self>> {
        let layout = data_dir::resolve(&default_root)?;
        let lock = InstanceLock::acquire(&default_root)?;
        Ok(cx.new(|cx| {
            let mut model = Self {
                default_root,
                layout,
                instance_lock: Some(lock),
                route: Route::Starting,
                core: None,
                meta: None,
                accounts: Vec::new(),
                current: None,
                profiles: Vec::new(),
                selected: None,
                games: Vec::new(),
                settings: Settings::default(),
                // Replaced by the machine's real bounds once connected.
                ram: settings::ram_bounds(0, config.ram_cap_mib, config.ram_share_percent),
                update_ready: true,
                check_finished: false,
                prestarter_exited: false,
                notices: Vec::new(),
                dialogs: Vec::new(),
                overlay: None,
                window: None,
                plugin_screen: Cell::new(false),
                start: Default::default(),
                demo: Default::default(),
                login: Default::default(),
                main: Default::default(),
                play: Default::default(),
                accounts_ui: Default::default(),
                logs: Default::default(),
                settings_ui: Default::default(),
                heads: HeadCache::default(),
                next_notice_id: 0,
                session_notices: std::collections::HashMap::new(),
                games_task: None,
                update_task: None,
                account_task: None,
                profiles_task: None,
                save_task: None,
                tray: None,
                hidden_for_game: false,
                running: HashSet::new(),
                quit_task: None,
                config,
            };
            model.watch_update_check(cx);
            model
        }))
    }

    /// Follows the prestarter: Play is held until its check is over or it is
    /// gone, and a prestarter that cannot be replaced is told to the player.
    /// Without a prestarter Play is never held.
    fn watch_update_check(&mut self, cx: &mut Context<Self>) {
        let Some(watch) = self.config.prestarter.clone() else {
            self.update_ready = true;
            return;
        };
        self.update_ready = false;
        let (mut exited, mut update) = (watch.exited, watch.update);
        self.update_task = Some(cx.spawn(async move |this, cx| {
            // A sender that is gone without a word counts as an exit: Play must
            // not hang on it.
            let _ = exited.wait_for(|exited| *exited).await;
            let alive = this.update(cx, |model, cx| model.on_prestarter_exited(cx));
            if alive.is_err() {
                return;
            }
            // The sender is gone without a value when the update failed.
            let Ok(outcome) = update.wait_for(Option::is_some).await.map(|v| *v) else {
                return;
            };
            if outcome == Some(PrestarterUpdate::NotWritable) {
                this.update(cx, |model, cx| {
                    let text = t(cx, "main-prestarter-not-writable");
                    model.push_notice(NoteKind::Warning, text, None, cx);
                })
                .ok();
            }
        }));
    }

    fn on_prestarter_exited(&mut self, cx: &mut Context<Self>) {
        self.prestarter_exited = true;
        self.refresh_update_ready(cx);
    }

    /// The prestarter's `check-finished` arrived.
    pub(super) fn on_check_finished(&mut self, cx: &mut Context<Self>) {
        self.check_finished = true;
        self.refresh_update_ready(cx);
    }

    fn refresh_update_ready(&mut self, cx: &mut Context<Self>) {
        let ready = update_ready(
            self.config.prestarter.is_some(),
            self.check_finished,
            self.prestarter_exited,
        );
        if ready != self.update_ready {
            self.update_ready = ready;
            cx.notify();
        }
    }

    /// Opens the secret store off the UI thread (the OS store may talk to the
    /// session bus), then runs `connect` and `then` with its result.
    ///
    /// Screens open the core only through `start()` or this. The caller puts
    /// the splash up (`Route::Starting`) before calling, so that no screen of
    /// its own, and no second call, can run while the probe is out; `then` is
    /// what follows `connect` (`connected`). The caller keeps the returned
    /// task: dropping it cancels the open.
    pub fn open_secrets(
        &mut self,
        config: CoreConfig,
        cx: &mut Context<Self>,
        then: fn(&mut Self, Result<(), StartError>, &mut Context<Self>),
    ) -> Task<()> {
        let name = config.project_name.clone();
        let root = self.layout.root().to_owned();
        let probe = cx.background_spawn(async move { open_secret_store(&name, &root) });
        cx.spawn(async move |this, cx| {
            let (secrets, backend) = probe.await;
            this.update(cx, |model, cx| {
                let result = model.connect(config, secrets, backend, cx);
                then(model, result, cx);
            })
            .ok();
        })
    }

    /// Builds the core for `config` on an already opened secret store, loads
    /// the player's settings and starts following the games. Nothing here
    /// talks to the backend.
    ///
    /// Only `open_secrets` calls this, once the probe is done; a screen that
    /// needs the core goes through `start()` or `open_secrets`, never here.
    ///
    /// `Instance::open` clears leftover alt copies on the calling thread.
    pub fn connect(
        &mut self,
        config: CoreConfig,
        secrets: Arc<dyn SecretStore>,
        backend: SecretBackend,
        cx: &mut Context<Self>,
    ) -> Result<(), StartError> {
        let contacts = self.last_contacts();
        let api = ApiClient::new(config.backend_url.clone())
            .map_err(|e| StartError::from_client(&e, contacts.clone()))?;
        let platform = Platform::current().ok_or_else(|| {
            StartError::local(
                "this platform is not supported".to_owned(),
                contacts.clone(),
            )
        })?;
        tracing::info!(?backend, "the secret store is open");
        let accounts = Accounts::new(
            api.clone(),
            self.layout.root().to_owned(),
            secrets,
            config.max_accounts,
        );
        let instance = Instance::open(config, self.layout.clone(), platform)
            .map(|instance| instance.with_launch_hooks(launch_hooks(&self.config.plugins)))
            .map_err(|e| StartError::local(e.to_string(), contacts.clone()))?;
        let skins = Skins::new(&self.layout)
            .map_err(|e| StartError::local(e.to_string(), contacts.clone()))?;
        let instance = Arc::new(instance);
        let games = Games::new(Arc::clone(&instance));

        self.load_settings();
        self.watch_games(games.clone(), cx);
        self.core = Some(Core {
            instance,
            api,
            accounts,
            games,
            skins: Arc::new(skins),
        });
        self.reload_accounts(cx);
        Ok(())
    }

    /// The contact lines the core kept; none before the first verified manifest.
    pub fn last_contacts(&self) -> Contacts {
        last_contacts(&self.layout).unwrap_or_else(|error| {
            tracing::warn!("cannot read the kept contacts: {error}");
            Contacts::default()
        })
    }

    /// Reads the settings of the data directory and the RAM bounds of the machine.
    pub(super) fn load_settings(&mut self) {
        self.settings = settings::load(&self.layout);
        self.ram = settings::ram_bounds(
            settings::physical_ram_bytes(),
            self.config.ram_cap_mib,
            self.config.ram_share_percent,
        );
    }

    /// Follows the game registry: a snapshot and then its notices, at every
    /// wakeup.
    fn watch_games(&mut self, games: Games, cx: &mut Context<Self>) {
        let mut changes = games.subscribe();
        self.games_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let alive = this.update(cx, |model, cx| model.sync_games(&games, cx));
                if alive.is_err() || changes.changed().await.is_err() {
                    break;
                }
            }
        }));
    }

    fn sync_games(&mut self, games: &Games, cx: &mut Context<Self>) {
        self.games = games.snapshot();
        for notice in games.take_notices() {
            self.on_game_notice(notice, cx);
        }
        self.follow_games_in_window(cx);
        cx.notify();
    }

    /// Reads the account list again, keeping what is known about the sessions.
    pub fn reload_accounts(&mut self, cx: &mut Context<Self>) {
        let Some(core) = &self.core else {
            return;
        };
        let infos = match core.accounts.list() {
            Ok(infos) => infos,
            Err(error) => {
                tracing::warn!("cannot read the accounts: {error}");
                return;
            }
        };
        let accounts: Vec<_> = infos
            .into_iter()
            .map(|info| {
                let needs_login = self
                    .accounts
                    .iter()
                    .any(|row| row.info.uuid == info.uuid && row.needs_login);
                AccountRow { info, needs_login }
            })
            .collect();
        for row in &self.accounts {
            if !accounts
                .iter()
                .any(|new| new.info.uuid == row.info.uuid && new.info.skin_url == row.info.skin_url)
            {
                self.heads.forget(row.info.uuid, cx);
            }
        }
        self.accounts = accounts;
        cx.notify();
    }

    /// Applies `change` to the settings and saves them, in order, off the UI
    /// thread.
    pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        change(&mut self.settings);
        let (layout, settings) = (self.layout.clone(), self.settings.clone());
        let previous = self.save_task.take();
        self.save_task = Some(cx.spawn(async move |_, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let saved = cx
                .background_spawn(async move { settings::save(&layout, &settings) })
                .await;
            if let Err(error) = saved {
                tracing::warn!("cannot save the settings: {error}");
            }
        }));
        cx.notify();
    }

    pub fn push_notice(
        &mut self,
        kind: NoteKind,
        text: impl Into<SharedString>,
        action: Option<(SharedString, ModelAction)>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = push_into(
            &mut self.notices,
            &mut self.next_notice_id,
            kind,
            text.into(),
            action,
        );
        cx.notify();
        id
    }

    pub fn dismiss_notice(&mut self, id: u64, cx: &mut Context<Self>) {
        self.notices.retain(|notice| notice.id != id);
        cx.notify();
    }

    pub fn show_dialog(&mut self, spec: DialogSpec, cx: &mut Context<Self>) {
        let area = SelectionArea::new(cx);
        self.dialogs.push(Dialog {
            spec,
            area,
            details_open: false,
        });
        cx.notify();
    }

    /// Closes the top dialog.
    pub fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialogs.pop();
        cx.notify();
    }

    /// A button of the top dialog: it closes the dialog, then does its action.
    pub fn press_dialog_button(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialogs.pop() else {
            return;
        };
        cx.notify();
        if let Some(Some(action)) = dialog.spec.actions.get(index) {
            action(self, cx);
        }
    }

    /// Opens or closes the technical text of the dialog at `index`.
    pub fn toggle_dialog_details(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(dialog) = self.dialogs.get_mut(index) {
            dialog.details_open = !dialog.details_open;
            cx.notify();
        }
    }

    pub fn set_overlay(&mut self, overlay: Option<Overlay>, cx: &mut Context<Self>) {
        self.overlay = overlay;
        cx.notify();
    }

    /// Shows another screen. Overlays belong to the main screen, so they close.
    pub fn set_route(&mut self, route: Route, cx: &mut Context<Self>) {
        self.route = route;
        self.overlay = None;
        cx.notify();
    }

    pub fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Puts the whole log of `source` on the clipboard.
    pub fn copy_source(&mut self, source: &CopySource, cx: &mut Context<Self>) {
        let offset = self.config.utc_offset_secs;
        let text = match source {
            CopySource::RunLog => Some(log_text(&self.config.run_log, offset, cx)),
            CopySource::GameLog(key) => self
                .games
                .iter()
                .find(|game| game.key == *key)
                .and_then(|game| game.log.as_ref())
                .map(|log| log_text(log, offset, cx)),
            CopySource::None => None,
        };
        if let Some(text) = text {
            self.copy_text(text, cx);
        }
    }

    /// The games of `profile_id` that have not ended.
    pub fn active_games(&self, profile_id: &str) -> Vec<&GameView> {
        self.games
            .iter()
            .filter(|game| game.key.profile_id == profile_id && game.end.is_none())
            .collect()
    }

    /// The selection area Ctrl+A acts on right now. None when a plugin draws
    /// the screen and nothing is over it: the app-wide handler takes the key.
    pub fn select_all_area(&self) -> Option<Entity<SelectionArea>> {
        if self.dialogs.is_empty() && self.overlay.is_none() && self.plugin_screen.get() {
            return None;
        }
        match select_target(!self.dialogs.is_empty(), self.overlay, &self.route) {
            SelectTarget::Dialog => self.dialogs.last().map(|dialog| dialog.area.clone()),
            SelectTarget::Accounts => self.accounts_ui.area(),
            SelectTarget::AddAccount | SelectTarget::Login => self.login.area(),
            SelectTarget::Settings => self.settings_ui.area(),
            SelectTarget::Logs => self.logs.area(),
            SelectTarget::Start => self.start.area(),
            SelectTarget::Demo => self.demo.area(),
            SelectTarget::Main => self.main.area(),
            SelectTarget::Nothing => None,
        }
    }

    /// Whether the demo build is the one running.
    pub fn is_demo(&self) -> bool {
        matches!(self.config.mode, Mode::Demo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_a_prefers_the_dialog_then_the_overlay_then_the_route() {
        let route = Route::Main;
        assert_eq!(
            select_target(true, Some(Overlay::Settings), &route),
            SelectTarget::Dialog
        );
        assert_eq!(
            select_target(false, Some(Overlay::Settings), &route),
            SelectTarget::Settings
        );
        assert_eq!(
            select_target(false, Some(Overlay::Accounts), &route),
            SelectTarget::Accounts
        );
        assert_eq!(
            select_target(false, Some(Overlay::AddAccount), &route),
            SelectTarget::AddAccount
        );
        assert_eq!(select_target(false, None, &route), SelectTarget::Main);
    }

    #[test]
    fn ctrl_a_follows_the_route_without_dialog_or_overlay() {
        let cases = [
            (Route::Logs, SelectTarget::Logs),
            (Route::Starting, SelectTarget::Start),
            (
                Route::StartFailed(StartError {
                    kind: StartErrorKind::Server,
                    contacts: Contacts::default(),
                    details: None,
                }),
                SelectTarget::Start,
            ),
            (Route::DemoSetup, SelectTarget::Demo),
            (Route::Login(LoginReason::NoAccount), SelectTarget::Login),
            (Route::Main, SelectTarget::Main),
            (Route::Plugin("shop".into()), SelectTarget::Main),
        ];
        for (route, target) in cases {
            assert_eq!(select_target(false, None, &route), target, "{route:?}");
        }
    }

    #[test]
    fn ctrl_a_on_a_plugin_route_selects_in_the_main_screen_it_shows() {
        let route = Route::Plugin("shop".into());
        assert_eq!(select_target(false, None, &route), SelectTarget::Main);
        assert_eq!(
            select_target(false, Some(Overlay::Settings), &route),
            SelectTarget::Settings
        );
        assert_eq!(select_target(true, None, &route), SelectTarget::Dialog);
    }

    #[test]
    fn a_plugin_route_keeps_the_main_screen_as_the_base() {
        assert!(Route::Main.shows_main());
        assert!(Route::Plugin("shop".into()).shows_main());
        assert!(!Route::Logs.shows_main());
        assert!(!Route::Login(LoginReason::NoAccount).shows_main());
    }

    #[test]
    fn play_waits_for_the_check_or_the_exit_of_the_prestarter() {
        // (has prestarter, check finished, exited) -> ready
        assert!(update_ready(false, false, false), "no prestarter");
        assert!(!update_ready(true, false, false));
        assert!(update_ready(true, true, false), "the signal");
        assert!(update_ready(true, false, true), "the exit");
        assert!(update_ready(true, true, true));
    }

    #[test]
    fn the_not_writable_notice_is_translated() {
        use crate::i18n::{Lang, Localizer};
        for lang in [Lang::En, Lang::Ru] {
            assert!(
                Localizer::new(lang).has("main-prestarter-not-writable"),
                "{lang:?}"
            );
        }
    }

    #[test]
    fn notice_ids_grow_and_are_never_reused() {
        let mut notices = Vec::new();
        let mut next = 0;
        let mut push = |notices: &mut Vec<Notice>| {
            push_into(notices, &mut next, NoteKind::Info, "text".into(), None)
        };
        let first = push(&mut notices);
        let second = push(&mut notices);
        assert!(second > first);
        notices.retain(|notice| notice.id != second);
        let third = push(&mut notices);
        assert!(third > second);
        let ids: Vec<u64> = notices.iter().map(|notice| notice.id).collect();
        assert_eq!(ids, [first, third]);
    }

    #[test]
    fn a_refused_start_shows_the_backend_message_verbatim() {
        let error = ClientError::Api {
            status: 403,
            code: "forbidden".to_owned(),
            message: "Вы заблокированы".to_owned(),
        };
        let start = StartError::from_client(&error, Contacts::default());
        assert_eq!(
            start.kind,
            StartErrorKind::Refused("Вы заблокированы".to_owned())
        );
        assert_eq!(start.details, None);
    }

    #[test]
    fn a_bare_status_is_a_server_error_with_the_status_in_the_details() {
        let start =
            StartError::from_client(&ClientError::Status { status: 503 }, Contacts::default());
        assert_eq!(start.kind, StartErrorKind::Server);
        assert_eq!(start.details.as_deref(), Some("HTTP status 503"));
    }

    #[test]
    fn an_account_error_is_a_server_error_unless_the_backend_spoke() {
        let contacts = Contacts(vec!["admin@example.org".to_owned()]);
        let io = AccountsError::Corrupt("bad".to_owned());
        let start = StartError::from_accounts(&io, contacts.clone());
        assert_eq!(start.kind, StartErrorKind::Server);
        assert_eq!(start.contacts, contacts);
        let api = AccountsError::Api(ClientError::Status { status: 500 });
        assert_eq!(
            StartError::from_accounts(&api, contacts).details.as_deref(),
            Some("HTTP status 500")
        );
    }
}
