//! A project build of the launcher: its backend and keys are compiled in, and
//! the prestarter installs and updates it.
//!
//! Started directly, the launcher only starts the prestarter and exits; the
//! prestarter starts it again with `--from-prestarter`.

use std::ffi::OsStr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use equil_core::clock::local_offset_secs;
use equil_core::config::CoreConfig;
use equil_core::data_dir::default_root;
use equil_core::game_log::GameLog;
use equil_core::prestarter::{self, start_prestarter};
use equil_core::single_instance::{self, Claim};
use equil_format::install::{ARG_DEBUG, ARG_FROM_PRESTARTER, LAUNCHER_LOG, install_dir};
use equil_ui::app::{self, AppConfig, Mode};
use equil_ui::components::Branding;
use equil_ui::i18n::Lang;
use equil_ui::plugin::Plugin;

use crate::{logging, show_running};

/// Everything a project build fixes at compile time.
pub struct ProjectConfig {
    pub core: CoreConfig,
    /// The build number, as the release's `required_build` counts it.
    pub build: i64,
    pub language: Lang,
    pub branding: Branding,
    pub ram_cap_mib: u32,
    pub ram_share_percent: u32,
    pub hide_to_tray_default: bool,
}

/// The launcher's arguments; anything else is ignored.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Args {
    /// The prestarter started this launcher and checks for updates itself.
    pub from_prestarter: bool,
    /// Writes `launcher.log` in the install directory.
    pub debug: bool,
}

/// Reads the arguments after the program name.
pub fn parse_args<S: AsRef<OsStr>>(args: impl IntoIterator<Item = S>) -> Args {
    let mut parsed = Args::default();
    for arg in args {
        let arg = arg.as_ref();
        if arg == ARG_FROM_PRESTARTER {
            parsed.from_prestarter = true;
        } else if arg == ARG_DEBUG {
            parsed.debug = true;
        }
    }
    parsed
}

/// Runs the project launcher until it quits. The `plugins` hook the app in
/// the order given.
pub fn run(config: ProjectConfig, plugins: Vec<Arc<dyn Plugin>>) -> ExitCode {
    let started = Instant::now();
    // Before any thread: the OS refuses to tell the local time to a process
    // that has more than one.
    let utc_offset_secs = local_offset_secs();
    let args = parse_args(std::env::args_os().skip(1));

    let root = match default_root(&config.core.project_name) {
        Ok(root) => root,
        Err(error) => {
            eprintln!("cannot find the data directory: {error}");
            return ExitCode::FAILURE;
        }
    };
    let install_dir = install_dir(&root);
    let run_log = GameLog::new();
    let log_file = args.debug.then(|| install_dir.join(LAUNCHER_LOG));
    let _log_guard = match logging::init(log_file.as_deref(), Some(&run_log), utc_offset_secs) {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("cannot set up logging: {error}");
            return ExitCode::FAILURE;
        }
    };

    if !args.from_prestarter {
        // The prestarter checks for updates and starts this launcher again.
        return match start_prestarter(&install_dir, args.debug) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                tracing::error!("cannot start the prestarter: {error}");
                ExitCode::FAILURE
            }
        };
    }

    let primary = match single_instance::claim(&root) {
        Ok(Claim::Primary(primary)) => primary,
        Ok(Claim::Secondary(secondary)) => return show_running(&secondary),
        Err(error) => {
            tracing::error!("cannot claim the data directory: {error}");
            return ExitCode::FAILURE;
        }
    };

    tracing::info!("launcher build {}", config.build);
    let prestarter = prestarter::follow(install_dir, config.core.public_keys.clone());
    let app_config = AppConfig {
        started,
        project_name: config.core.project_name.clone(),
        mode: Mode::Project(config.core),
        branding: config.branding,
        language: config.language,
        ram_cap_mib: config.ram_cap_mib,
        ram_share_percent: config.ram_share_percent,
        hide_to_tray_default: config.hide_to_tray_default,
        run_log,
        utc_offset_secs,
        prestarter: Some(prestarter),
        single: Some(primary),
        plugins,
    };
    match app::run(app_config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("the launcher stopped: {error:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_arguments_mean_a_plain_start() {
        assert_eq!(parse_args::<&str>([]), Args::default());
    }

    #[test]
    fn both_flags_are_read_in_any_order() {
        let both = Args {
            from_prestarter: true,
            debug: true,
        };
        assert_eq!(parse_args(["--debug", "--from-prestarter"]), both);
        assert_eq!(parse_args(["--from-prestarter", "--debug"]), both);
        assert_eq!(
            parse_args(["--debug"]),
            Args {
                from_prestarter: false,
                debug: true
            }
        );
    }

    #[test]
    fn other_arguments_are_ignored() {
        assert_eq!(
            parse_args(["--unknown", "x", "--from-prestarter", "-d", "--debug=1"]),
            Args {
                from_prestarter: true,
                debug: false
            }
        );
    }
}
