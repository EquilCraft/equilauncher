//! One launcher instance: the entry point that ties the core together for
//! Play. It fetches and verifies the manifest, syncs the profile and its
//! assets, starts a game session and runs the game.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use equil_api::client::{ApiClient, ClientError};
use equil_api::wire::ProfileInfo;
use equil_format::contacts::Contacts;
use equil_format::hash::Blake3Hash;
use equil_format::manifest::Manifest;
use equil_format::paths::{PathError, ProfileId};
use equil_format::platform::Platform;
use tokio::sync::{mpsc, watch};

use crate::accounts::{AccountsError, ActiveAccount};
use crate::alt::{self, AltError, AltWarning};
use crate::assets::{AssetsInfo, sync_assets};
use crate::cancel::CancelToken;
use crate::config::CoreConfig;
use crate::data_dir::Layout;
use crate::download::{DownloadError, Downloader, Progress};
use crate::game::{self, GameError, GameExit, SessionKeeper};
use crate::game_log::GameLog;
use crate::hooks::{LaunchHook, LaunchInfo};
use crate::launch::{LaunchContext, LaunchError, build_command};
use crate::locks::{
    FileLock, LockError, lock_runtime_shared_or_cancel, lock_sync_or_cancel, try_lock_play,
    try_lock_run,
};
use crate::sync::{
    ModSelection, SyncError, SyncReport, SyncRequest, VerifyMode, cached_view, fetch_manifest,
    sync_profile, view_manifest,
};
use crate::verify::{TamperGuard, VerifyCache, VerifyError, watch_set};

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("this account already plays this profile")]
    AlreadyPlaying,
    #[error("invalid profile id: {0}")]
    ProfileId(#[from] PathError),
    /// The backend's profile list has no such profile for this account. A
    /// test server is listed only to its testers, so it looks the same.
    #[error("this server is not available to this account")]
    ProfileUnavailable,
    /// A backend error; its message is for the player.
    #[error("{0}")]
    Api(#[from] ClientError),
    #[error(transparent)]
    Accounts(#[from] AccountsError),
    #[error(transparent)]
    Download(DownloadError),
    #[error(transparent)]
    Sync(SyncError),
    /// Play was cancelled before the game started. No session was created;
    /// unfinished downloads keep their `.part` files.
    #[error("cancelled")]
    Cancelled,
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
    /// The manifest has no Java runtime for the launcher's platform.
    #[error(
        "this profile has no Java for {platform}, contact the administrator{}",
        contacts_suffix(contacts)
    )]
    NoJava {
        platform: Platform,
        contacts: Contacts,
    },
}

impl From<DownloadError> for InstanceError {
    fn from(error: DownloadError) -> Self {
        match error {
            DownloadError::Cancelled => Self::Cancelled,
            other => Self::Download(other),
        }
    }
}

impl From<SyncError> for InstanceError {
    fn from(error: SyncError) -> Self {
        match error {
            SyncError::Cancelled => Self::Cancelled,
            SyncError::Download(DownloadError::Cancelled) => Self::Cancelled,
            other => Self::Sync(other),
        }
    }
}

/// Awaits a network call, giving up on a cancel. Only for futures that own no
/// file work: dropping one must leave nothing half done.
async fn or_cancel<T, E>(
    cancel: &CancelToken,
    fut: impl Future<Output = Result<T, E>>,
) -> Result<T, InstanceError>
where
    InstanceError: From<E>,
{
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(InstanceError::Cancelled),
        result = fut => Ok(result?),
    }
}

/// `: {contacts}`, or nothing when there is nothing to show.
fn contacts_suffix(contacts: &Contacts) -> String {
    let text = contacts.to_string();
    if text.is_empty() {
        String::new()
    } else {
        format!(": {text}")
    }
}

/// What to play.
#[derive(Debug, Clone)]
pub struct PlayRequest {
    /// The id of a profile in the backend's list; Play reads the list again
    /// itself, because a test server's `manifest_url` expires.
    pub profile_id: String,
    /// The player's choice per optional mod group id (`true` is on); groups
    /// without a choice keep the manifest's default, unknown ids are ignored.
    pub mods: BTreeMap<String, bool>,
    pub max_memory_mib: u32,
}

/// The manifest [`Instance::view_manifest`] read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestView {
    pub manifest: Manifest,
    /// The backend or the storage could not be reached, so this is the last
    /// verified copy.
    pub offline: bool,
}

/// True when `error` says the backend or the storage cannot be reached, as
/// opposed to an answer that must not be worked around.
fn is_unreachable(error: &InstanceError) -> bool {
    matches!(
        error,
        InstanceError::Api(ClientError::Network(_))
            | InstanceError::Accounts(AccountsError::Api(ClientError::Network(_)))
            | InstanceError::Download(
                DownloadError::FetchFailed { .. } | DownloadError::Failed { .. }
            )
            | InstanceError::Sync(SyncError::Download(
                DownloadError::FetchFailed { .. } | DownloadError::Failed { .. }
            ))
    )
}

/// What [`Instance::play`] is doing. A cancel is honoured up to
/// [`PlayPhase::Starting`]; later it changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlayPhase {
    /// Taking the play lock, asking the backend, fetching the manifest.
    #[default]
    Preparing,
    /// Another launcher process holds the sync lock of the profile.
    WaitingForLock,
    /// Looking at the files on disk and what they should be.
    Checking,
    /// Downloading files; it alternates with `Checking`.
    Downloading,
    /// Creating the game session and building the command.
    Starting,
    /// The game process is running.
    Running,
}

/// Where progress and the game console go, and how Play is cancelled.
pub struct PlayEvents {
    pub progress: watch::Sender<Progress>,
    /// Receives every phase change of the Play.
    pub phase: watch::Sender<PlayPhase>,
    /// Cancelling it stops Play before the game starts, with
    /// [`InstanceError::Cancelled`]; it has no effect after
    /// [`PlayPhase::Starting`].
    pub cancel: CancelToken,
    /// The console of this game, for debug mode; the output is dropped when
    /// `None`.
    pub log: Option<GameLog>,
    /// Cancelling it kills the running game, which then ends like any exit
    /// with `stopped` set. Unlike `cancel` it counts only once the game runs;
    /// one set before that kills the game right after its spawn.
    pub stop: CancelToken,
    /// Gets the warnings about the alt copy as soon as the copy exists, long
    /// before the game ends; they are also in [`PlayOutcome::alt_warnings`].
    pub alt_warnings: Option<mpsc::UnboundedSender<AltWarning>>,
}

#[derive(Debug)]
pub struct PlayOutcome {
    pub exit: GameExit,
    pub sync: SyncReport,
    /// Problems with the alt copy; empty when the game ran in the real client.
    pub alt_warnings: Vec<AltWarning>,
}

/// What one Play works on, borrowed from [`Instance::play`].
struct Job<'a> {
    dl: &'a Downloader,
    id: &'a ProfileId,
    manifest: &'a Manifest,
    manifest_hash: &'a Blake3Hash,
    selection: &'a ModSelection,
    game_dir: &'a Path,
    progress: &'a watch::Sender<Progress>,
    alt_warnings: Option<&'a mpsc::UnboundedSender<AltWarning>>,
}

/// What the game needs to start.
struct RunSetup {
    dir: PathBuf,
    assets: Option<AssetsInfo>,
    /// Watches `dir` from the moment its files were last verified.
    guard: (TamperGuard, mpsc::UnboundedReceiver<PathBuf>),
}

/// The directory the game runs in, with everything made ready for it.
struct Prepared {
    run: RunSetup,
    /// Set when the game dir is an alt copy to delete after the game.
    alt: Option<alt::AltCopy>,
    sync: SyncReport,
    warnings: Vec<AltWarning>,
    /// Shared lock on the Java runtime, held until the game has ended.
    runtime: Option<FileLock>,
}

pub struct Instance {
    config: CoreConfig,
    layout: Layout,
    platform: Platform,
    api: ApiClient,
    cache: VerifyCache,
    /// Tests only: alt copies copy linked folders instead of linking them.
    copy_linked: bool,
    /// Run in order right after the command line is built.
    hooks: Vec<Arc<dyn LaunchHook>>,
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
            copy_linked: false,
            hooks: Vec::new(),
        })
    }

    /// Sets the hooks that may change the command of every launch, in the
    /// order they run.
    #[must_use]
    pub fn with_launch_hooks(mut self, hooks: Vec<Arc<dyn LaunchHook>>) -> Self {
        self.hooks = hooks;
        self
    }

    /// For tests only: alt copies copy the linked folders as on a file system
    /// without links, which warns the player.
    #[doc(hidden)]
    #[must_use]
    pub fn copy_linked_folders(mut self) -> Self {
        self.copy_linked = true;
        self
    }

    /// The profile `id` as the backend lists it to `account` right now.
    ///
    /// The list is fetched every time: a test profile's `manifest_url` carries
    /// a short-lived key, so an old one must not be reused. The URL's query is
    /// a secret; never show or log it.
    pub async fn profile(
        &self,
        account: &ActiveAccount,
        id: &str,
    ) -> Result<ProfileInfo, InstanceError> {
        let profiles = account
            .authorized(|token| {
                let api = &self.api;
                async move { api.profiles(&token).await }
            })
            .await?;
        profiles
            .into_iter()
            .find(|profile| profile.id == id)
            .ok_or(InstanceError::ProfileUnavailable)
    }

    /// The verified manifest of the profile `profile_id`, for showing its mod
    /// groups: no file is hashed, no sync state or lock is touched.
    ///
    /// The backend's list and storage are asked fresh; an unchanged ref costs
    /// a `304`. When the backend or the storage cannot be reached the last
    /// verified copy is returned with `offline` set, or the error when there
    /// is none. A manifest that fails verification, or a profile the backend
    /// does not list for `account`, is never answered from the copy.
    pub async fn view_manifest(
        &self,
        account: &ActiveAccount,
        profile_id: &str,
    ) -> Result<ManifestView, InstanceError> {
        let id = ProfileId::new(profile_id)?;
        let error = match self.view_fresh(account, &id, profile_id).await {
            Ok(manifest) => {
                return Ok(ManifestView {
                    manifest,
                    offline: false,
                });
            }
            Err(error) if is_unreachable(&error) => error,
            Err(error) => return Err(error),
        };
        let (layout, keys) = (self.layout.clone(), self.config.public_keys.clone());
        let cached = tokio::task::spawn_blocking({
            let id = id.clone();
            move || cached_view(&layout, &id, &keys)
        })
        .await
        .map_err(|e| SyncError::Io {
            path: self.layout.state(&id),
            source: std::io::Error::other(e),
        })??;
        match cached {
            Some(manifest) => Ok(ManifestView {
                manifest,
                offline: true,
            }),
            None => Err(error),
        }
    }

    async fn view_fresh(
        &self,
        account: &ActiveAccount,
        id: &ProfileId,
        profile_id: &str,
    ) -> Result<Manifest, InstanceError> {
        let profile = self.profile(account, profile_id).await?;
        let meta = self.api.meta().await?;
        let dl = Downloader::new(meta.storage, self.config.parallel_downloads)?;
        Ok(view_manifest(
            &dl,
            &profile.manifest_url,
            id,
            &self.config.public_keys,
            &self.layout,
        )
        .await?)
    }

    /// Syncs the profile and runs its game for `account`; returns when the
    /// game has ended. An instance runs any number of games at once, but
    /// never one profile twice for the same account, here or in another
    /// launcher process.
    pub async fn play(
        &self,
        account: &ActiveAccount,
        req: PlayRequest,
        events: PlayEvents,
    ) -> Result<PlayOutcome, InstanceError> {
        let id = ProfileId::new(&req.profile_id)?;
        let cancel = &events.cancel;
        events.phase.send_replace(PlayPhase::Preparing);
        if cancel.is_cancelled() {
            return Err(InstanceError::Cancelled);
        }
        // Held until this function returns, after the alt copy is removed.
        let _playing = try_lock_play(&self.layout, &id, account.info().uuid)
            .await?
            .ok_or(InstanceError::AlreadyPlaying)?;

        let meta = or_cancel(cancel, self.api.meta()).await?;
        let dl = Downloader::new(meta.storage, self.config.parallel_downloads)?
            .with_cancel(cancel.clone())
            .with_phase(events.phase.clone());
        let game_dir = self.layout.clients(&id);

        // Everything up to the guard runs under the sync lock, so no other
        // launcher changes the files in between.
        let mut waited = false;
        let sync_lock = lock_sync_or_cancel(&self.layout, &id, cancel, || {
            waited = true;
            events.phase.send_replace(PlayPhase::WaitingForLock);
        })
        .await?
        .ok_or(InstanceError::Cancelled)?;
        if waited {
            events.phase.send_replace(PlayPhase::Preparing);
        }
        // Right before the manifest, after any wait for the lock: the key in
        // a test profile's URL expires. Not raced with the cancel: dropping
        // a token refresh midway would lose the rotated refresh token. The
        // API client's request timeout bounds the wait. A cancel wins over
        // an error of the fetch.
        let profile = self.profile(account, &req.profile_id).await;
        if cancel.is_cancelled() {
            return Err(InstanceError::Cancelled);
        }
        let profile = profile?;
        let (manifest, manifest_hash) = fetch_manifest(
            &dl,
            &profile.manifest_url,
            &id,
            &self.config.public_keys,
            &self.layout,
        )
        .await?;
        let selection = ModSelection::resolve(&manifest, &req.mods);
        // Before the run lock, so the real and the alt path both refuse.
        if manifest.java_for(self.platform).is_none() {
            return Err(InstanceError::NoJava {
                platform: self.platform,
                contacts: manifest.contacts.clone(),
            });
        }
        events.phase.send_replace(PlayPhase::Checking);
        // Nobody holds the run lock: play in the real client. Otherwise the
        // profile already runs and this account gets an alt copy. The run
        // lock comes before any sync: a running game's files are never
        // touched.
        let run_lock = try_lock_run(&self.layout, &id).await?;
        let job = Job {
            dl: &dl,
            id: &id,
            manifest: &manifest,
            manifest_hash: &manifest_hash,
            selection: &selection,
            game_dir: &game_dir,
            progress: &events.progress,
            alt_warnings: events.alt_warnings.as_ref(),
        };
        let prepared = match &run_lock {
            Some(_) => self.prepare_real(&job).await?,
            None => self.prepare_alt(&job).await?,
        };
        drop(sync_lock);

        let Prepared {
            run,
            alt,
            sync,
            warnings,
            runtime,
        } = prepared;
        // The last point where a cancel counts: from `Starting` on the game
        // runs to its end.
        if cancel.is_cancelled() {
            // The files were not handed over to a game.
            self.cache.invalidate(&id);
            if let Some(copy) = alt
                && let Err(error) = copy.remove()
            {
                tracing::warn!("removing the alt copy failed: {error}");
            }
            return Err(InstanceError::Cancelled);
        }
        events.phase.send_replace(PlayPhase::Starting);
        let result = self.launch(account, &req, &manifest, run, &events).await;
        if let Some(copy) = alt
            && let Err(error) = copy.remove()
        {
            tracing::warn!("removing the alt copy failed: {error}");
        }
        drop(runtime);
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

    /// Syncs the real client and starts watching it. The watch starts as soon
    /// as the sync has verified the files, so a change after that is seen by
    /// the guard of the game and by the verification cache.
    async fn prepare_real(&self, job: &Job<'_>) -> Result<Prepared, InstanceError> {
        let mode = if self
            .cache
            .is_clean(job.id, job.manifest_hash, job.selection)
        {
            VerifyMode::PresenceOnly
        } else {
            VerifyMode::Full
        };
        // Until the sync has finished nobody may rely on the files.
        self.cache.invalidate(job.id);
        // Assets first: the strict files must not wait for them between
        // being verified and being watched. Its `resources` copies are kept by
        // the strict cleanup below.
        let assets = match &job.manifest.assets {
            Some(refs) => {
                Some(sync_assets(job.dl, &self.layout, refs, job.game_dir, job.progress).await?)
            }
            None => None,
        };
        let keep = assets
            .as_ref()
            .map(|a| a.resource_copies.as_slice())
            .unwrap_or_default();
        let request = SyncRequest {
            manifest: job.manifest,
            platform: self.platform,
            selection: job.selection,
            mode,
            keep,
        };
        let synced = sync_profile(job.dl, &self.layout, &request, job.progress).await?;
        let assets = assets.map(|a| a.info);
        let watch = watch_set(&self.layout, job.manifest, self.platform, job.game_dir);
        let guard = TamperGuard::start(&watch)?;
        self.cache
            .mark_verified(job.id, job.manifest_hash, job.selection, &watch)?;
        Ok(Prepared {
            run: RunSetup {
                dir: job.game_dir.to_owned(),
                assets,
                guard,
            },
            alt: None,
            sync: synced.report,
            warnings: Vec::new(),
            runtime: synced.runtime,
        })
    }

    /// Makes an alt copy of the running real client and syncs nothing into
    /// it: whatever the current manifest or mod selection is, the alt runs the
    /// files the real client has, so after an admin update it runs the old
    /// ones. The fetched manifest still decides `linked`, the assets, the
    /// watch set and the launch.
    async fn prepare_alt(&self, job: &Job<'_>) -> Result<Prepared, InstanceError> {
        // The runtime the alt uses must not change while it runs.
        let runtime = match job.manifest.launch.for_platform(self.platform).java {
            Some(java) => Some(
                lock_runtime_shared_or_cancel(&self.layout, &java.dir, job.dl.cancel_token())
                    .await?
                    .ok_or(InstanceError::Cancelled)?,
            ),
            None => None,
        };
        let copy = if self.copy_linked {
            alt::create_with(
                &self.layout,
                job.id,
                job.game_dir,
                &job.manifest.linked,
                false,
            )?
        } else {
            alt::create(&self.layout, job.id, job.game_dir, &job.manifest.linked)?
        };
        let dir = copy.dir.clone();
        let warnings = copy.warnings.clone();
        if let Some(sender) = job.alt_warnings {
            for warning in &warnings {
                // The receiver may be gone; the outcome still has them.
                let _ = sender.send(*warning);
            }
        }
        let rest = async {
            let assets = match &job.manifest.assets {
                Some(refs) => Some(
                    sync_assets(job.dl, &self.layout, refs, &dir, job.progress)
                        .await?
                        .info,
                ),
                None => None,
            };
            let watch = watch_set(&self.layout, job.manifest, self.platform, &dir);
            let guard = TamperGuard::start(&watch)?;
            Ok::<_, InstanceError>((assets, guard))
        }
        .await;
        match rest {
            Ok((assets, guard)) => Ok(Prepared {
                run: RunSetup { dir, assets, guard },
                alt: Some(copy),
                sync: SyncReport::default(),
                warnings,
                runtime,
            }),
            Err(error) => {
                if let Err(cleanup) = copy.remove() {
                    tracing::warn!("removing the alt copy failed: {cleanup}");
                }
                Err(error)
            }
        }
    }

    /// Starts the game session and the game in `game_dir` and waits for the
    /// game to end.
    async fn launch(
        &self,
        account: &ActiveAccount,
        req: &PlayRequest,
        manifest: &Manifest,
        run: RunSetup,
        events: &PlayEvents,
    ) -> Result<GameExit, InstanceError> {
        let RunSetup {
            dir: game_dir,
            assets,
            guard,
        } = run;
        let session = account
            .authorized(|token| {
                let api = &self.api;
                let profile_id = &req.profile_id;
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
            game_dir,
            java_root: self.layout.java_root(),
            assets,
            username: account.info().username.clone(),
            uuid: account.info().uuid,
            game_token: session.game_token,
            max_memory_mib: req.max_memory_mib,
            session_values: session.values,
        };
        let mut spec = match build_command(&manifest.launch, &ctx) {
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
        let info = LaunchInfo {
            profile_id: &req.profile_id,
            account: account.info(),
            manifest,
            game_dir: &ctx.game_dir,
        };
        for hook in &self.hooks {
            hook.pre_launch(&info, &mut spec);
        }
        Ok(game::run(
            &spec,
            guard,
            keeper,
            events.log.clone(),
            &events.phase,
            &events.stop,
        )
        .await?)
    }
}
