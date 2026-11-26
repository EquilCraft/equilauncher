//! The run: lock, check, install or update, start the launcher.
//!
//! Everything here is driven by [`run`]. The window sits behind [`FlowUi`] so
//! that tests drive the flow without a display; [`WindowUi`] is the real one.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use equil_format::install::{InstallRecord, PrestarterLocation, STAGED_PRESTARTER};
use equil_format::platform::{Os, Platform};
use equil_format::release::{Artifact, ArtifactKind};
use tokio::sync::mpsc;
use tokio::time::sleep;

use crate::check::{CheckError, Release, fetch_release};
use crate::config::Config;
use crate::fetch::{FetchError, Fetcher};
use crate::install::{Install, InstallError, is_current};
use crate::link::{
    CloseAnswer, Launched, LinkError, Timeouts, close_for_update, send_check_finished,
    start_launcher, wait_launcher_exit,
};
use crate::model::{Choice, Failure, Progress, Screen};
use crate::ui::UiHandle;

/// The part of a failed spawn the flow retries: the file was written a
/// moment ago and another thread's `fork` may still hold it open.
const SPAWN_RETRIES: usize = 5;
const SPAWN_RETRY_PAUSE: Duration = Duration::from_millis(20);

/// What the flow needs to know about its surroundings.
#[derive(Debug, Clone)]
pub struct Env {
    pub config: Config,
    /// The default root: the launcher's channel and `launcher.lock` live here.
    pub root: PathBuf,
    pub install: Install,
    pub platform: Platform,
    pub debug: bool,
    /// Where this prestarter runs from; `None` when unknown.
    pub own: Option<PrestarterLocation>,
    pub timeouts: Timeouts,
    /// How long a launcher that exits with status 127 counts as a conflict.
    pub conflict_window: Duration,
    /// How long to wait for a closing launcher to free `launcher.lock`.
    pub update_wait: Duration,
    /// The first pause between download attempts.
    pub backoff: Duration,
}

impl Env {
    pub fn new(
        config: Config,
        root: PathBuf,
        platform: Platform,
        debug: bool,
        own: Option<PrestarterLocation>,
    ) -> Self {
        Self {
            install: Install::new(&root),
            config,
            root,
            platform,
            debug,
            own,
            timeouts: Timeouts::default(),
            conflict_window: Duration::from_secs(2),
            update_wait: Duration::from_secs(30),
            backoff: Duration::from_millis(500),
        }
    }
}

/// The window, as the flow sees it.
pub trait FlowUi {
    /// Shows `screen`. The first call opens the window.
    fn show(&mut self, screen: Screen);
    /// The player's next choice. `Close` once the window is gone.
    fn choice(&mut self) -> impl Future<Output = Choice>;
}

/// The real window: opens it through `open` on the first `show`.
pub struct WindowUi {
    handle: UiHandle,
    open: Option<Box<dyn FnOnce() + Send>>,
}

impl WindowUi {
    /// `open` asks the main thread to run the window; it is called once.
    pub fn new(handle: UiHandle, open: impl FnOnce() + Send + 'static) -> Self {
        Self {
            handle,
            open: Some(Box::new(open)),
        }
    }
}

impl FlowUi for WindowUi {
    fn show(&mut self, screen: Screen) {
        // The screen is stored first, so the window draws it from its first frame.
        self.handle.show(screen);
        if let Some(open) = self.open.take() {
            open();
        }
    }

    async fn choice(&mut self) -> Choice {
        self.handle.choice().await
    }
}

/// How the run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    /// The player closed the window; nothing was started.
    Cancelled,
}

/// Stores where this prestarter lives, when that changed.
pub fn record_own_location(install: &Install, own: &PrestarterLocation) {
    let mut record = load_record(install);
    if record.prestarter.as_ref() == Some(own) {
        return;
    }
    record.prestarter = Some(own.clone());
    if let Err(e) = install.write_record(&record) {
        tracing::warn!("cannot record the prestarter location: {e}");
    }
}

/// A damaged record is a first run.
fn load_record(install: &Install) -> InstallRecord {
    install.read_record().unwrap_or_else(|e| {
        tracing::warn!("ignoring the install record: {e}");
        InstallRecord::new()
    })
}

/// The whole run, after the lock is taken.
pub async fn run<U: FlowUi>(env: &Env, ui: U) -> Outcome {
    let mut flow = Flow {
        env,
        ui,
        record: load_record(&env.install),
        release: None,
    };
    let outcome = flow.drive().await;
    let Flow { ui, release, .. } = flow;
    // The window has done its job; staging the prestarter is not its business.
    drop(ui);
    if outcome == Outcome::Finished {
        stage_prestarter(env, release.as_ref()).await;
    }
    outcome
}

/// Why one install attempt stopped.
enum Stop {
    Cancelled,
    Failed(Failure),
}

enum Verdict {
    /// Nothing to install: up to date, or no usable release.
    Current,
    Update,
}

enum Start {
    Started(Launched),
    /// A launcher that cannot run here, and a different kind may.
    Conflict,
    Failed,
}

struct Flow<'a, U> {
    env: &'a Env,
    ui: U,
    record: InstallRecord,
    /// The newest verified release of this run.
    release: Option<Release>,
}

impl<U: FlowUi> Flow<'_, U> {
    async fn drive(&mut self) -> Outcome {
        match self.env.install.launcher_path(&self.record) {
            Some(path) => self.normal(path).await,
            None => self.install_and_start().await,
        }
    }

    /// A launcher is installed: start it at once and check in the background.
    async fn normal(&mut self, path: PathBuf) -> Outcome {
        let launched = match self.start(&path).await {
            Start::Started(l) => Some(l),
            Start::Conflict => {
                self.switch_to_appimage();
                return self.install_and_start().await;
            }
            Start::Failed => None,
        };
        let saved = self.env.install.saved_sequence();
        self.release = self.check(saved).await;
        match self.verdict(&path) {
            Verdict::Current => self.finish_current(launched).await,
            Verdict::Update => self.update(launched).await,
        }
    }

    /// Fetches the release and keeps its verified copies.
    async fn check(&self, saved: Option<u64>) -> Option<Release> {
        let release = match fetch_release(&self.env.config, saved).await {
            Ok(release) => release,
            Err(e) => {
                tracing::warn!("update check failed: {e}");
                return None;
            }
        };
        if let Err(e) = self
            .env
            .install
            .save_release(&release.ref_bytes, &release.manifest_bytes)
        {
            tracing::warn!("cannot save the release: {e}");
            return None;
        }
        Some(release)
    }

    fn verdict(&self, path: &Path) -> Verdict {
        let Some(release) = &self.release else {
            return Verdict::Current;
        };
        let artifact = match release.artifact(self.record.launcher_kind, self.env.platform) {
            Ok(artifact) => artifact,
            Err(e) => {
                tracing::warn!("no launcher to install: {e}");
                return Verdict::Current;
            }
        };
        let named = self.record.launcher_file.as_deref() == Some(artifact.file_name.as_str());
        if named && is_current(path, artifact) {
            Verdict::Current
        } else {
            Verdict::Update
        }
    }

    /// The check is over and nothing is to be installed.
    async fn finish_current(&mut self, mut launched: Option<Launched>) -> Outcome {
        if self.notify(&mut launched).await {
            self.switch_to_appimage();
            return self.install_and_start().await;
        }
        Outcome::Finished
    }

    /// An update is available and the launcher runs.
    async fn update(&mut self, mut launched: Option<Launched>) -> Outcome {
        let env = self.env;
        let answer = match launched.as_mut() {
            Some(l) => close_for_update(&env.root, Some(l), env.timeouts).await,
            None => CloseAnswer::NoLauncher,
        };
        match answer {
            CloseAnswer::Busy => {
                tracing::info!("the launcher is busy; the update waits for the next start");
                self.finish_current(launched).await
            }
            CloseAnswer::Closing => {
                if wait_launcher_exit(&env.root, env.update_wait).await {
                    self.install_and_start().await
                } else {
                    tracing::warn!("the launcher did not exit; the update waits");
                    Outcome::Finished
                }
            }
            CloseAnswer::NoLauncher => {
                if !launched.as_mut().is_none_or(Launched::has_exited) {
                    tracing::warn!("the launcher does not answer; the update waits");
                    return Outcome::Finished;
                }
                // A launcher that failed to start holds no lock; one that
                // still runs (or is starting) does, and must not be replaced.
                if !wait_launcher_exit(&env.root, Duration::ZERO).await {
                    tracing::warn!("the launcher still holds its lock; the update waits");
                    return Outcome::Finished;
                }
                let conflict = match launched.as_mut() {
                    Some(l) => self.can_switch() && l.conflict(env.conflict_window).await,
                    None => false,
                };
                if conflict {
                    self.switch_to_appimage();
                }
                self.install_and_start().await
            }
        }
    }

    /// Installs, starts the launcher, tells it the check is over. On Linux a
    /// launcher that cannot run switches to the AppImage kind, once.
    async fn install_and_start(&mut self) -> Outcome {
        loop {
            let path = match self.install_loop().await {
                Ok(path) => path,
                Err(Stop::Cancelled) | Err(Stop::Failed(_)) => return Outcome::Cancelled,
            };
            let mut launched = match self.start(&path).await {
                Start::Started(l) => Some(l),
                Start::Conflict => {
                    self.switch_to_appimage();
                    continue;
                }
                Start::Failed => None,
            };
            if self.notify(&mut launched).await {
                self.switch_to_appimage();
                continue;
            }
            return Outcome::Finished;
        }
    }

    /// Sends `check-finished`. True when the launcher turned out to be a
    /// conflict: it never came up, and exited with status 127.
    async fn notify(&mut self, launched: &mut Option<Launched>) -> bool {
        let Some(l) = launched.as_mut() else {
            return false;
        };
        if send_check_finished(&self.env.root, Some(l), self.env.timeouts).await {
            return false;
        }
        tracing::warn!("could not tell the launcher that the check is over");
        self.can_switch() && l.conflict(self.env.conflict_window).await
    }

    /// Only the plain Linux launcher has an AppImage to fall back to.
    fn can_switch(&self) -> bool {
        self.env.platform.os == Os::Linux && self.record.launcher_kind == ArtifactKind::Launcher
    }

    /// Takes effect in memory; the record is written with the install.
    fn switch_to_appimage(&mut self) {
        tracing::warn!("the launcher cannot run here; switching to the AppImage");
        self.record.launcher_kind = ArtifactKind::LauncherAppimage;
    }

    async fn start(&self, path: &Path) -> Start {
        for attempt in 0..SPAWN_RETRIES {
            match start_launcher(path, self.env.debug) {
                Ok(l) => return Start::Started(l),
                Err(LinkError::Conflict { .. }) if self.can_switch() => return Start::Conflict,
                Err(LinkError::Spawn { source, .. })
                    if source.kind() == std::io::ErrorKind::ExecutableFileBusy
                        && attempt + 1 < SPAWN_RETRIES =>
                {
                    sleep(SPAWN_RETRY_PAUSE).await;
                }
                Err(e) => {
                    tracing::error!("{e}");
                    return Start::Failed;
                }
            }
        }
        Start::Failed
    }

    /// Installs the launcher; a failure shows H3 and Retry tries again.
    async fn install_loop(&mut self) -> Result<PathBuf, Stop> {
        loop {
            match self.try_install().await {
                Ok(path) => return Ok(path),
                Err(Stop::Cancelled) => return Err(Stop::Cancelled),
                Err(Stop::Failed(failure)) => {
                    // The next attempt starts from a fresh release.
                    self.release = None;
                    self.ui.show(Screen::Failed(failure));
                    match self.ui.choice().await {
                        Choice::Retry => {}
                        Choice::Close => return Err(Stop::Cancelled),
                    }
                }
            }
        }
    }

    async fn try_install(&mut self) -> Result<PathBuf, Stop> {
        let env = self.env;
        if self.release.is_none() {
            let saved = env.install.saved_sequence();
            let release = fetch_release(&env.config, saved).await.map_err(|e| {
                tracing::warn!("{e}");
                Stop::Failed(e.failure())
            })?;
            env.install
                .save_release(&release.ref_bytes, &release.manifest_bytes)
                .map_err(failed_install)?;
            self.release = Some(release);
        }
        let Some(release) = &self.release else {
            return Err(Stop::Failed(Failure::Unavailable));
        };
        let artifact = release
            .artifact(self.record.launcher_kind, env.platform)
            .map_err(|e| {
                tracing::warn!("{e}");
                Stop::Failed(CheckError::failure(&e))
            })?
            .clone();
        let fetcher = Fetcher::new(release.storages.clone()).with_backoff(env.backoff);
        let part = env.install.part_path(&artifact).map_err(failed_install)?;

        self.ui.show(Screen::Progress(Progress::default()));
        download(&mut self.ui, &fetcher, &artifact, &part).await?;
        env.install
            .commit_launcher(&mut self.record, &artifact)
            .map_err(failed_install)
    }
}

fn failed_install(e: InstallError) -> Stop {
    tracing::warn!("{e}");
    Stop::Failed(match e {
        InstallError::Io { .. } => Failure::Unavailable,
        InstallError::Format { .. }
        | InstallError::InvalidFileName(_)
        | InstallError::Mismatch { .. } => Failure::Damaged,
    })
}

fn failed_fetch(e: &FetchError) -> Stop {
    tracing::warn!("download failed: {e}");
    Stop::Failed(if e.is_damage() {
        Failure::Damaged
    } else {
        Failure::Unavailable
    })
}

/// Downloads the artifact to `dest`, feeding the window. `Close` from the
/// window cancels the download.
async fn download<U: FlowUi>(
    ui: &mut U,
    fetcher: &Fetcher,
    artifact: &Artifact,
    dest: &Path,
) -> Result<(), Stop> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Progress>();
    let mut on_progress = move |p: Progress| {
        // The receiver lives as long as the download does.
        let _ = tx.send(p);
    };
    let result = {
        let transfer = fetcher.download(&artifact.hash, artifact.size, dest, &mut on_progress);
        tokio::pin!(transfer);
        loop {
            tokio::select! {
                result = &mut transfer => break Some(result),
                Some(p) = rx.recv() => ui.show(Screen::Progress(p)),
                choice = ui.choice() => {
                    if choice == Choice::Close {
                        break None;
                    }
                }
            }
        }
    };
    match result {
        Some(Ok(())) => Ok(()),
        Some(Err(e)) => Err(failed_fetch(&e)),
        None => {
            // Dropping the transfer left the partial file behind.
            let _ = tokio::fs::remove_file(dest).await;
            Err(Stop::Cancelled)
        }
    }
}

/// Last: when this prestarter differs from its artifact and no valid staged
/// copy waits, download the artifact to `prestarter.new` for the launcher.
async fn stage_prestarter(env: &Env, release: Option<&Release>) {
    let (Some(release), Some(own)) = (release, env.own.as_ref()) else {
        return;
    };
    let Some(artifact) = release.manifest.artifact(own.kind, env.platform) else {
        tracing::debug!("the release has no {} artifact", own.kind);
        return;
    };
    if is_current(Path::new(&own.path), artifact) || env.install.staged_is(artifact) {
        return;
    }
    let staged = env.install.staged_path();
    let part = env.install.dir().join(format!("{STAGED_PRESTARTER}.part"));
    let fetcher = Fetcher::new(release.storages.clone()).with_backoff(env.backoff);
    let result = fetcher
        .download(&artifact.hash, artifact.size, &part, &mut |_| {})
        .await;
    let result = match result {
        Ok(()) => tokio::fs::rename(&part, &staged)
            .await
            .map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    match result {
        Ok(()) => tracing::info!("staged the new prestarter"),
        Err(e) => {
            tracing::warn!("cannot stage the new prestarter: {e}");
            let _ = tokio::fs::remove_file(&part).await;
        }
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use crate::test_support::{self as ts, TestServer};
    use equil_format::channel::default_socket_path;
    use equil_format::hash::hash_bytes;
    use equil_format::platform::Arch;
    use equil_format::release::ReleaseManifest;
    use equil_format::storage::object_key;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixListener;

    const PLATFORM: Platform = Platform::new(Os::Linux, Arch::X86_64);

    /// A window that records what it was shown and answers what the test sends.
    struct FakeUi {
        shown: Arc<Mutex<Vec<Screen>>>,
        choices: mpsc::UnboundedReceiver<Choice>,
    }

    impl FlowUi for FakeUi {
        fn show(&mut self, screen: Screen) {
            self.shown.lock().unwrap().push(screen);
        }

        async fn choice(&mut self) -> Choice {
            match self.choices.recv().await {
                Some(choice) => choice,
                None => std::future::pending().await,
            }
        }
    }

    struct Window {
        shown: Arc<Mutex<Vec<Screen>>>,
        send: mpsc::UnboundedSender<Choice>,
    }

    impl Window {
        fn new() -> (Self, FakeUi) {
            let shown = Arc::new(Mutex::new(Vec::new()));
            let (send, choices) = mpsc::unbounded_channel();
            (
                Self {
                    shown: shown.clone(),
                    send,
                },
                FakeUi { shown, choices },
            )
        }

        fn screens(&self) -> Vec<Screen> {
            self.shown.lock().unwrap().clone()
        }

        async fn wait_for(&self, wanted: impl Fn(&Screen) -> bool) {
            for _ in 0..500 {
                if self.screens().iter().any(&wanted) {
                    return;
                }
                sleep(Duration::from_millis(10)).await;
            }
            panic!("the window never showed the screen");
        }
    }

    /// Answers every connection with `reply` and reports the request lines.
    fn fake_primary(root: &Path, reply: &'static [u8]) -> mpsc::UnboundedReceiver<String> {
        let listener = UnixListener::bind(default_socket_path(root)).unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let tx = tx.clone();
                tokio::spawn(async move {
                    let mut line = String::new();
                    let mut reader = BufReader::new(&mut stream);
                    if reader.read_line(&mut line).await.is_ok() {
                        let _ = tx.send(line.trim_end().to_owned());
                    }
                    let _ = stream.write_all(reply).await;
                    let mut rest = Vec::new();
                    let _ = stream.read_to_end(&mut rest).await;
                });
            }
        });
        rx
    }

    /// The next `n` request lines, in arrival order.
    async fn lines(rx: &mut mpsc::UnboundedReceiver<String>, n: usize) -> Vec<String> {
        let mut all = Vec::new();
        while all.len() < n {
            match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
                Ok(Some(line)) => all.push(line),
                _ => break,
            }
        }
        all
    }

    /// A launcher script that records its arguments in `marker`.
    fn launcher_script(marker: &Path, version: u32) -> Vec<u8> {
        format!(
            "#!/bin/sh\n# version {version}\necho \"$@\" > {}\nexit 0\n",
            marker.display()
        )
        .into_bytes()
    }

    struct Fixture {
        server: TestServer,
        root: tempfile::TempDir,
        env: Env,
    }

    impl Fixture {
        async fn new() -> Self {
            let server = TestServer::start().await;
            let root = tempfile::tempdir().unwrap();
            let config = Config::parse(
                None,
                Some(server.url().as_str()),
                Some(&ts::key().public_key().to_string()),
                None,
            )
            .unwrap();
            let mut env = Env::new(config, root.path().to_owned(), PLATFORM, false, None);
            env.timeouts = Timeouts {
                connect: Duration::from_millis(500),
                reply: Duration::from_secs(5),
            };
            env.backoff = Duration::from_millis(1);
            env.conflict_window = Duration::from_millis(500);
            env.update_wait = Duration::from_secs(5);
            Self { server, root, env }
        }

        fn marker(&self) -> PathBuf {
            self.root.path().join("marker")
        }

        /// Publishes `artifacts` (with their bytes in storage) as build 1.
        fn publish(&self, sequence: u64, artifacts: &[(ArtifactKind, &str, &[u8])]) {
            let entries = artifacts
                .iter()
                .map(|(kind, name, bytes)| {
                    self.server
                        .put(&object_key(&hash_bytes(bytes)), bytes.to_vec());
                    ts::artifact(*kind, PLATFORM, name, bytes)
                })
                .collect();
            let manifest = ReleaseManifest::new(1, sequence, entries);
            let ref_url = ts::publish(&self.server, &ts::key(), &manifest);
            self.server
                .set_meta(&ts::meta_json(&[self.server.url()], Some((1, &ref_url))));
        }

        async fn run(&self) -> (Outcome, Window) {
            let (window, ui) = Window::new();
            let outcome = run(&self.env, ui).await;
            (outcome, window)
        }

        fn installed(&self, name: &str) -> Option<Vec<u8>> {
            std::fs::read(self.env.install.dir().join(name)).ok()
        }

        async fn marker_text(&self) -> String {
            for _ in 0..500 {
                if let Ok(text) = std::fs::read_to_string(self.marker()) {
                    return text;
                }
                sleep(Duration::from_millis(10)).await;
            }
            panic!("the launcher never ran");
        }
    }

    #[tokio::test]
    async fn first_run_installs_starts_and_sends_check_finished() {
        let f = Fixture::new().await;
        let script = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &script)]);
        let mut primary = fake_primary(f.root.path(), b"closing\n");

        let (outcome, window) = f.run().await;

        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(f.installed("launcher").unwrap(), script);
        assert_eq!(f.marker_text().await.trim(), "--from-prestarter");
        assert_eq!(lines(&mut primary, 1).await, ["check-finished"]);
        let record = f.env.install.read_record().unwrap();
        assert_eq!(record.launcher_file.as_deref(), Some("launcher"));
        assert!(f.installed("release.json").is_some());
        assert!(matches!(
            window.screens().first(),
            Some(Screen::Progress(_))
        ));
        assert!(
            window
                .screens()
                .iter()
                .any(|s| matches!(s, Screen::Progress(p) if p.done == p.total && p.total > 0))
        );
    }

    #[tokio::test]
    async fn debug_is_passed_to_the_launcher() {
        let mut f = Fixture::new().await;
        f.env.debug = true;
        let script = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &script)]);
        let _primary = fake_primary(f.root.path(), b"closing\n");
        f.run().await;
        assert_eq!(f.marker_text().await.trim(), "--from-prestarter --debug");
    }

    #[tokio::test]
    async fn an_up_to_date_run_downloads_nothing() {
        let f = Fixture::new().await;
        let script = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &script)]);
        let mut primary = fake_primary(f.root.path(), b"closing\n");
        f.run().await;
        lines(&mut primary, 1).await;
        f.marker_text().await;
        let object = format!("/{}", object_key(&hash_bytes(&script)));
        assert_eq!(f.server.requests_for(&object), 1);

        let (outcome, window) = f.run().await;

        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(f.server.requests_for(&object), 1);
        assert!(window.screens().is_empty());
        assert_eq!(lines(&mut primary, 1).await, ["check-finished"]);
    }

    #[tokio::test]
    async fn an_update_answered_closing_replaces_the_launcher_and_starts_it() {
        let f = Fixture::new().await;
        let v1 = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &v1)]);
        let mut primary = fake_primary(f.root.path(), b"closing\n");
        f.run().await;
        lines(&mut primary, 1).await;
        f.marker_text().await;
        std::fs::remove_file(f.marker()).unwrap();

        let v2 = launcher_script(&f.marker(), 2);
        f.publish(2, &[(ArtifactKind::Launcher, "launcher", &v2)]);
        let (outcome, _) = f.run().await;

        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(f.installed("launcher").unwrap(), v2);
        assert_eq!(f.marker_text().await.trim(), "--from-prestarter");
        assert_eq!(
            lines(&mut primary, 2).await,
            ["close-for-update", "check-finished"]
        );
    }

    #[tokio::test]
    async fn an_update_answered_busy_leaves_the_file() {
        let f = Fixture::new().await;
        let v1 = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &v1)]);
        let mut primary = fake_primary(f.root.path(), b"busy\n");
        f.run().await;
        lines(&mut primary, 1).await;
        f.marker_text().await;

        let v2 = launcher_script(&f.marker(), 2);
        f.publish(2, &[(ArtifactKind::Launcher, "launcher", &v2)]);
        let (outcome, window) = f.run().await;

        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(f.installed("launcher").unwrap(), v1);
        assert!(window.screens().is_empty());
        assert_eq!(
            lines(&mut primary, 2).await,
            ["close-for-update", "check-finished"]
        );
    }

    #[tokio::test]
    async fn an_update_waits_when_the_launcher_lock_is_held() {
        let f = Fixture::new().await;
        let v1 = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &v1)]);
        f.run().await;
        f.marker_text().await;

        // The launcher has exited, but another process holds its lock.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(f.root.path().join(equil_format::channel::LOCK_FILE))
            .unwrap();
        lock.lock().unwrap();
        let v2 = launcher_script(&f.marker(), 2);
        f.publish(2, &[(ArtifactKind::Launcher, "launcher", &v2)]);
        let (outcome, window) = f.run().await;

        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(f.installed("launcher").unwrap(), v1);
        assert!(window.screens().is_empty());
    }

    #[tokio::test]
    async fn a_failed_check_still_sends_check_finished() {
        let f = Fixture::new().await;
        let v1 = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &v1)]);
        let mut primary = fake_primary(f.root.path(), b"closing\n");
        f.run().await;
        lines(&mut primary, 1).await;
        f.marker_text().await;

        // The backend no longer announces a launcher.
        f.server.set_meta(&ts::meta_json(&[f.server.url()], None));
        let (outcome, _) = f.run().await;

        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(f.installed("launcher").unwrap(), v1);
        assert_eq!(lines(&mut primary, 1).await, ["check-finished"]);
    }

    #[tokio::test]
    async fn a_damaged_download_fails_and_retry_succeeds() {
        let f = Fixture::new().await;
        let script = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &script)]);
        let key = object_key(&hash_bytes(&script));
        f.server.put(&key, b"garbage".to_vec());
        let _primary = fake_primary(f.root.path(), b"closing\n");
        let (window, ui) = Window::new();

        let driver = async {
            window
                .wait_for(|s| matches!(s, Screen::Failed(Failure::Damaged)))
                .await;
            assert!(f.installed("launcher").is_none());
            f.server.put(&key, script.clone());
            window.send.send(Choice::Retry).unwrap();
        };
        let (outcome, ()) = tokio::join!(run(&f.env, ui), driver);

        assert_eq!(outcome, Outcome::Finished);
        assert_eq!(f.installed("launcher").unwrap(), script);
        assert_eq!(f.marker_text().await.trim(), "--from-prestarter");
        assert!(f.installed("launcher.part").is_none());
    }

    #[tokio::test]
    async fn close_on_the_failure_screen_ends_the_run() {
        let f = Fixture::new().await;
        let script = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &script)]);
        f.server
            .put(&object_key(&hash_bytes(&script)), b"garbage".to_vec());
        let (window, ui) = Window::new();

        let driver = async {
            window.wait_for(|s| matches!(s, Screen::Failed(_))).await;
            window.send.send(Choice::Close).unwrap();
        };
        let (outcome, ()) = tokio::join!(run(&f.env, ui), driver);

        assert_eq!(outcome, Outcome::Cancelled);
        assert!(f.installed("launcher").is_none());
        assert!(!f.marker().exists());
    }

    #[tokio::test]
    async fn close_during_a_download_cancels_it() {
        let f = Fixture::new().await;
        let script = launcher_script(&f.marker(), 1);
        f.publish(1, &[(ArtifactKind::Launcher, "launcher", &script)]);
        let object = format!("/{}", object_key(&hash_bytes(&script)));
        f.server.slow(&object, Duration::from_secs(30));
        let (window, ui) = Window::new();

        let driver = async {
            window.wait_for(|s| matches!(s, Screen::Progress(_))).await;
            window.send.send(Choice::Close).unwrap();
        };
        let started = std::time::Instant::now();
        let (outcome, ()) = tokio::join!(run(&f.env, ui), driver);

        assert_eq!(outcome, Outcome::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(20));
        assert!(f.installed("launcher").is_none());
        assert!(f.installed("launcher.part").is_none());
        assert!(!f.marker().exists());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_conflict_switches_to_the_appimage() {
        let f = Fixture::new().await;
        let plain = b"#!/bin/sh\nexit 127\n".to_vec();
        let appimage = launcher_script(&f.marker(), 1);
        f.publish(
            1,
            &[
                (ArtifactKind::Launcher, "launcher", &plain),
                (
                    ArtifactKind::LauncherAppimage,
                    "launcher.AppImage",
                    &appimage,
                ),
            ],
        );

        let (outcome, _) = f.run().await;

        assert_eq!(outcome, Outcome::Finished);
        let record = f.env.install.read_record().unwrap();
        assert_eq!(record.launcher_kind, ArtifactKind::LauncherAppimage);
        assert_eq!(record.launcher_file.as_deref(), Some("launcher.AppImage"));
        assert_eq!(f.installed("launcher.AppImage").unwrap(), appimage);
        assert!(f.installed("launcher").is_none());
        assert_eq!(f.marker_text().await.trim(), "--from-prestarter");
    }

    #[tokio::test]
    async fn the_prestarter_is_staged_when_its_artifact_differs() {
        let mut f = Fixture::new().await;
        let own_file = f.root.path().join("own-prestarter");
        std::fs::write(&own_file, b"old prestarter").unwrap();
        f.env.own = Some(PrestarterLocation {
            path: own_file.to_str().unwrap().to_owned(),
            kind: ArtifactKind::Prestarter,
        });
        let launcher = launcher_script(&f.marker(), 1);
        let new = b"new prestarter".to_vec();
        f.publish(
            1,
            &[
                (ArtifactKind::Launcher, "launcher", &launcher),
                (ArtifactKind::Prestarter, "prestarter", &new),
            ],
        );
        let _primary = fake_primary(f.root.path(), b"closing\n");

        f.run().await;
        assert_eq!(f.installed("prestarter.new").unwrap(), new);
        assert!(f.installed("prestarter.new.part").is_none());

        // A valid staged copy is not downloaded again.
        let object = format!("/{}", object_key(&hash_bytes(&new)));
        assert_eq!(f.server.requests_for(&object), 1);
        f.run().await;
        assert_eq!(f.server.requests_for(&object), 1);
    }

    #[tokio::test]
    async fn an_up_to_date_prestarter_is_not_staged() {
        let mut f = Fixture::new().await;
        let own_file = f.root.path().join("own-prestarter");
        let same = b"same prestarter".to_vec();
        std::fs::write(&own_file, &same).unwrap();
        f.env.own = Some(PrestarterLocation {
            path: own_file.to_str().unwrap().to_owned(),
            kind: ArtifactKind::Prestarter,
        });
        let launcher = launcher_script(&f.marker(), 1);
        f.publish(
            1,
            &[
                (ArtifactKind::Launcher, "launcher", &launcher),
                (ArtifactKind::Prestarter, "prestarter", &same),
            ],
        );
        let _primary = fake_primary(f.root.path(), b"closing\n");

        f.run().await;

        assert!(f.installed("prestarter.new").is_none());
    }

    #[tokio::test]
    async fn the_own_location_is_recorded_once() {
        let root = tempfile::tempdir().unwrap();
        let install = Install::new(root.path());
        let own = PrestarterLocation {
            path: "/opt/prestarter".to_owned(),
            kind: ArtifactKind::Prestarter,
        };
        record_own_location(&install, &own);
        assert_eq!(install.read_record().unwrap().prestarter, Some(own.clone()));
        let appimage = PrestarterLocation {
            path: "/opt/p.AppImage".to_owned(),
            kind: ArtifactKind::PrestarterAppimage,
        };
        record_own_location(&install, &appimage);
        assert_eq!(install.read_record().unwrap().prestarter, Some(appimage));
    }
}
