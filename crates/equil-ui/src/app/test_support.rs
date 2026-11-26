//! Helpers of the gpui tests of the shell: a model in the demo mode on a
//! temporary data directory, so no test reaches the OS secret store or the
//! network.

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use equil_core::accounts::ActiveAccount;
use equil_core::games::{GameEnd, GameKey};
use gpui::{Context, Entity, TestAppContext};
use tempfile::TempDir;

use super::{AppConfig, LauncherModel, Mode};
use crate::components::Branding;
use crate::i18n::{self, Lang};
use crate::plugin::Plugin;
use crate::text::{input, selection};
use crate::theme::Theme;

/// A demo-mode config with `plugins`.
pub(crate) fn config(plugins: Vec<Arc<dyn Plugin>>) -> AppConfig {
    AppConfig {
        started: Instant::now(),
        project_name: "equil-test".to_owned(),
        mode: Mode::Demo,
        branding: Branding::demo(),
        language: Lang::En,
        ram_cap_mib: 4096,
        ram_share_percent: 50,
        hide_to_tray_default: false,
        run_log: Default::default(),
        utc_offset_secs: 0,
        prestarter: None,
        single: None,
        plugins,
    }
}

/// A model on an empty temporary data directory (so a started model ends at
/// the demo setup), with the theme, the English strings and the key bindings
/// set. The directory lives as long as the returned guard.
pub(crate) fn model(
    cx: &mut TestAppContext,
    plugins: Vec<Arc<dyn Plugin>>,
) -> (TempDir, Entity<LauncherModel>) {
    let dir = tempfile::tempdir().expect("a temporary data directory");
    let root = dir.path().to_owned();
    let model = cx.update(|cx| {
        cx.set_global(Theme::default());
        i18n::init(cx, Lang::En);
        selection::bind_keys(cx);
        input::bind_keys(cx);
        LauncherModel::create_at(Rc::new(config(plugins)), root, cx)
    });
    let model = model.expect("a model on a fresh directory");
    (dir, model)
}

/// The lines the recorders of a test wrote, in the order they ran.
pub(crate) type Log = Arc<Mutex<Vec<String>>>;

/// A plugin that writes one line per hook call: its name, the hook and what
/// the model looked like at that moment.
pub(crate) struct Recorder {
    pub(crate) name: &'static str,
    pub(crate) log: Log,
}

impl Recorder {
    /// Recorders named `names`, as plugins in this order, and their shared log.
    pub(crate) fn plugins(names: &[&'static str]) -> (Vec<Arc<dyn Plugin>>, Log) {
        let log = Log::default();
        let plugins = names
            .iter()
            .map(|name| {
                Arc::new(Self {
                    name,
                    log: Arc::clone(&log),
                }) as Arc<dyn Plugin>
            })
            .collect();
        (plugins, log)
    }

    fn write(&self, line: String) {
        if let Ok(mut log) = self.log.lock() {
            log.push(format!("{} {line}", self.name));
        }
    }
}

impl Plugin for Recorder {
    fn start(&self, model: &mut LauncherModel, _cx: &mut Context<LauncherModel>) {
        self.write(format!(
            "start route={:?} core={}",
            model.route,
            model.core.is_some()
        ));
    }

    fn login(
        &self,
        account: &ActiveAccount,
        _model: &mut LauncherModel,
        _cx: &mut Context<LauncherModel>,
    ) {
        self.write(format!("login {}", account.info().uuid));
    }

    fn game_ended(
        &self,
        key: &GameKey,
        _end: &GameEnd,
        model: &mut LauncherModel,
        _cx: &mut Context<LauncherModel>,
    ) {
        self.write(format!(
            "game_ended {} dialogs={}",
            key.profile_id,
            model.dialogs.len()
        ));
    }
}

/// The recorded lines, copied out.
pub(crate) fn lines(log: &Log) -> Vec<String> {
    log.lock().map(|log| log.clone()).unwrap_or_default()
}
