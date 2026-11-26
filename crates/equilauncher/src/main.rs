//! The demo launcher: it asks for the backend URL, pins the key on first use
//! and has no prestarter and no self-update.

use std::process::ExitCode;

use equil_core::clock::local_offset_secs;
use equil_core::data_dir::default_root;
use equil_core::game_log::GameLog;
use equil_core::single_instance::{self, Claim, Request, Secondary};
use equil_ui::app::{self, AppConfig, Mode};
use equil_ui::components::Branding;
use equil_ui::i18n::Lang;
use equilauncher::logging;

/// The demo's data directory and application id.
const PROJECT_NAME: &str = "equilauncher-demo";
const RAM_CAP_MIB: u32 = 16 * 1024;
const RAM_SHARE_PERCENT: u32 = 60;

fn main() -> ExitCode {
    // Before any thread: the OS refuses to tell the local time to a process
    // that has more than one.
    let utc_offset_secs = local_offset_secs();

    let root = match default_root(PROJECT_NAME) {
        Ok(root) => root,
        Err(error) => {
            eprintln!("cannot find the data directory: {error}");
            return ExitCode::FAILURE;
        }
    };
    let primary = match single_instance::claim(&root) {
        Ok(Claim::Primary(primary)) => primary,
        Ok(Claim::Secondary(secondary)) => return show_running(&secondary, utc_offset_secs),
        Err(error) => {
            eprintln!("cannot claim the data directory: {error}");
            return ExitCode::FAILURE;
        }
    };

    let run_log = GameLog::new();
    let _log_guard = match logging::init(None, Some(&run_log), utc_offset_secs) {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("cannot set up logging: {error}");
            return ExitCode::FAILURE;
        }
    };

    let config = AppConfig {
        project_name: PROJECT_NAME.to_owned(),
        mode: Mode::Demo,
        branding: Branding::demo(),
        language: Lang::En,
        ram_cap_mib: RAM_CAP_MIB,
        ram_share_percent: RAM_SHARE_PERCENT,
        hide_to_tray_default: true,
        run_log,
        utc_offset_secs,
        update_check: None,
        single: Some(primary),
    };
    match app::run(config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("the launcher stopped: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Another launcher runs: asks it to show its window and exits. A failure to
/// reach it is only logged, so a second start never ends in an error.
fn show_running(secondary: &Secondary, utc_offset_secs: i32) -> ExitCode {
    // A secondary has no run log; the lines only go to stderr.
    let _log_guard = logging::init(None, None, utc_offset_secs).ok();
    let sent = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())
        .and_then(|runtime| {
            runtime
                .block_on(secondary.send(Request::Show))
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
    if let Err(error) = sent {
        tracing::warn!("cannot ask the running launcher to show its window: {error}");
    }
    ExitCode::SUCCESS
}
