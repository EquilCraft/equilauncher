//! One launcher instance: the entry point that ties the core together for
//! Play. It fetches and verifies the manifest, syncs the profile and its
//! assets, starts a game session and runs the game.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use equi_api::client::{ApiClient, ClientError};
use equi_api::wire::ProfileInfo;
use equi_format::manifest::Manifest;
use equi_format::paths::{PathError, ProfileId};
use equi_format::platform::Platform;
use tokio::sync::{mpsc, watch};

use crate::accounts::{AccountsError, ActiveAccount};
use crate::alt::{self, AltError, AltWarning};
use crate::assets::{AssetsInfo, sync_assets};
use crate::config::CoreConfig;
use crate::data_dir::Layout;
use crate::download::{DownloadError, Downloader, Progress};
use crate::game::{self, GameError, GameExit, GameOutputLine, SessionKeeper};
use crate::launch::{LaunchContext, LaunchError, build_command};
use crate::locks::{LockError, lock_sync, try_lock_run};
use crate::sync::{ModSelection, SyncError, SyncReport, VerifyMode, fetch_manifest, sync_profile};
use crate::verify::{TamperGuard, VerifyCache, VerifyError, watch_set};

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("a game is already running in this launcher")]
    AlreadyRunning,
    #[error("invalid profile id: {0}")]
    ProfileId(#[from] PathError),
    /// A backend error; its message is for the player.
    #[error("{0}")]
    Api(#[from] ClientError),
    #[error(transparent)]
    Accounts(#[from] AccountsError),
    #[error(transparent)]
    Download(#[from] DownloadError),
    #[error(transparent)]
    Sync(#[from] SyncError),
    #[error(transparent)]
    Verify(#[from] VerifyError),
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error(transparent)]
    Alt(#[from] AltError),
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error(transparent)]
    Game(#[from] GameError),
}

/// What to play.
#[derive(Debug, Clone)]
pub struct PlayRequest {
    pub profile: ProfileInfo,
    /// The optional mod groups that are on; `None` is the manifest's default.
    pub selection: Option<ModSelection>,
    pub max_memory_mib: u32,
}

/// Where progress and game output go.
pub struct PlayEvents {
    pub progress: watch::Sender<Progress>,
    /// Game output for debug mode; dropped when `None`.
    pub output: Option<mpsc::Sender<GameOutputLine>>,
}

#[derive(Debug)]
pub struct PlayOutcome {
    pub exit: GameExit,
    pub sync: SyncReport,
    /// Problems with the alt copy; empty when the game ran in the real client.
    pub alt_warnings: Vec<AltWarning>,
}

/// Marks the instance as running a game for as long as it lives.
struct RunningGuard<'a>(&'a AtomicBool);

impl<'a> RunningGuard<'a> {
    fn acquire(flag: &'a AtomicBool) -> Option<Self> {
        if flag.swap(true, Ordering::SeqCst) {
            None
        } else {
            Some(Self(flag))
        }
    }
}

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub struct Instance {
    config: CoreConfig,
    layout: Layout,
    platform: Platform,
    api: ApiClient,
    cache: VerifyCache,
    running: AtomicBool,
}

impl Instance {
    pub fn open(
        config: CoreConfig,
        layout: Layout,
        platform: Platform,
    ) -> Result<Self, InstanceError> {
        // Copies of games that ended without cleaning up, e.g. after a crash.
        alt::cleanup_leftovers(&layout)?;
        let api = ApiClient::new(config.backend_url.clone())?;
        Ok(Self {
            config,
            layout,
            platform,
            api,
            cache: VerifyCache::default(),
            running: AtomicBool::new(false),
        })
    }

    /// Syncs the profile and runs its game for `account`; returns when the
    /// game has ended. One game runs per instance.
    pub async fn play(
        &self,
        account: &ActiveAccount,
        req: PlayRequest,
        events: PlayEvents,
    ) -> Result<PlayOutcome, InstanceError> {
        let _running = RunningGuard::acquire(&self.running).ok_or(InstanceError::AlreadyRunning)?;
        let id = ProfileId::new(&req.profile.id)?;

        let meta = self.api.meta().await?;
        let dl = Downloader::new(meta.storage, self.config.parallel_downloads)?;
        let game_dir = self.layout.clients(&id);

        // Syncing and taking the run lock happen under one sync lock, so no
        // other launcher changes the files in between.
        let sync_lock = lock_sync(&self.layout, &id).await?;
        let (manifest, manifest_hash) = fetch_manifest(
            &dl,
            &req.profile.manifest_url,
            &id,
            &self.config.public_keys,
            &self.layout,
        )
        .await?;
        let selection = req
            .selection
            .clone()
            .unwrap_or_else(|| ModSelection::defaults(&manifest));
        let mode = if self.cache.is_clean(&id, &manifest_hash, &selection) {
            VerifyMode::PresenceOnly
        } else {
            VerifyMode::Full
        };
        let synced = sync_profile(
            &dl,
            &self.layout,
            &manifest,
            self.platform,
            &selection,
            mode,
            &events.progress,
        )
        .await;
        let sync = match synced {
            Ok(report) => report,
            Err(error) => {
                // A half-finished sync must not count as verified.
                self.cache.invalidate(&id);
                return Err(error.into());
            }
        };
        let assets = match &manifest.assets {
            Some(refs) => {
                Some(sync_assets(&dl, &self.layout, refs, &game_dir, &events.progress).await?)
            }
            None => None,
        };
        let watch = watch_set(&self.layout, &manifest, self.platform, &game_dir);
        self.cache
            .mark_verified(&id, &manifest_hash, &selection, &watch)?;
        // Nobody holds the run lock: play in the real client. Otherwise the
        // profile already runs and this account gets an alt copy, made while
        // the sync lock still keeps the real client from changing.
        let run_lock = try_lock_run(&self.layout, &id)?;
        let alt = match run_lock {
            Some(_) => None,
            None => Some(alt::create(&self.layout, &id, &game_dir, &manifest.linked)?),
        };
        drop(sync_lock);

        let (dir, warnings) = match &alt {
            Some(copy) => (copy.dir.clone(), copy.warnings.clone()),
            None => (game_dir, Vec::new()),
        };
        let result = self
            .launch(account, &req, &manifest, assets, &dir, events.output)
            .await;
        if let Some(copy) = alt
            && let Err(error) = copy.remove()
        {
            tracing::warn!("removing the alt copy failed: {error}");
        }
        drop(run_lock);
        let exit = result?;
        if exit.tampered.is_some() {
            self.cache.invalidate(&id);
        }
        Ok(PlayOutcome {
            exit,
            sync,
            alt_warnings: warnings,
        })
    }

    /// Starts the game session and the game in `game_dir` and waits for the
    /// game to end.
    async fn launch(
        &self,
        account: &ActiveAccount,
        req: &PlayRequest,
        manifest: &Manifest,
        assets: Option<AssetsInfo>,
        game_dir: &Path,
        output: Option<mpsc::Sender<GameOutputLine>>,
    ) -> Result<GameExit, InstanceError> {
        let watch = watch_set(&self.layout, manifest, self.platform, game_dir);
        let guard = TamperGuard::start(&watch)?;
        let session = account
            .authorized(|token| {
                let api = &self.api;
                let profile_id = &req.profile.id;
                async move { api.create_session(&token, profile_id).await }
            })
            .await?;
        let keeper = SessionKeeper {
            account: account.clone(),
            api: self.api.clone(),
            session_id: session.id.clone(),
            extend_interval: std::time::Duration::from_secs(session.extend_interval),
        };
        let ctx = LaunchContext {
            platform: self.platform,
            game_dir: game_dir.to_owned(),
            java_root: self.layout.java_root(),
            assets,
            username: account.info().username.clone(),
            uuid: account.info().uuid,
            game_token: session.game_token,
            max_memory_mib: req.max_memory_mib,
            session_values: session.values,
        };
        let spec = match build_command(&manifest.launch, &ctx) {
            Ok(spec) => spec,
            Err(error) => {
                // The game never started, so nobody extends this session.
                if let Err(revoke) = account
                    .authorized(|token| {
                        let api = &self.api;
                        let id = &keeper.session_id;
                        async move { api.revoke_session(&token, id).await }
                    })
                    .await
                {
                    tracing::warn!("revoking the game session failed: {revoke}");
                }
                return Err(error.into());
            }
        };
        Ok(game::run(&spec, guard, keeper, output).await?)
    }
}
