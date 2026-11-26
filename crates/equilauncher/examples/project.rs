//! A project build of the launcher, configured at compile time through the
//! environment (interim: M8 replaces it with `launcher.toml`):
//!
//! - `EQUIL_PROJECT_NAME`: names the data directory (default `equilauncher`);
//! - `EQUIL_BACKEND_URL`: default `http://127.0.0.1:8080/`;
//! - `EQUIL_PUBLIC_KEYS`: comma-separated base64 Ed25519 keys (default none);
//! - `EQUIL_LANGUAGE`: `en` or `ru` (default `en`);
//! - `EQUIL_BUILD`: the build number (default `0`).
//!
//! It is meant to run under the prestarter; started directly it starts the
//! recorded prestarter and exits.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

use equil_core::config::CoreConfig;
use equil_format::sign::PublicKey;
use equil_ui::components::Branding;
use equil_ui::i18n::Lang;
use equilauncher::{Launcher, ProjectConfig};
use url::Url;

const PROJECT_NAME: Option<&str> = option_env!("EQUIL_PROJECT_NAME");
const BACKEND_URL: Option<&str> = option_env!("EQUIL_BACKEND_URL");
const PUBLIC_KEYS: Option<&str> = option_env!("EQUIL_PUBLIC_KEYS");
const LANGUAGE: Option<&str> = option_env!("EQUIL_LANGUAGE");
const BUILD: Option<&str> = option_env!("EQUIL_BUILD");

const RAM_CAP_MIB: u32 = 16 * 1024;
const RAM_SHARE_PERCENT: u32 = 60;

fn main() -> ExitCode {
    match config() {
        Ok(config) => Launcher::new(config).run(),
        Err(error) => {
            eprintln!("bad compiled-in configuration: {error}");
            ExitCode::FAILURE
        }
    }
}

fn config() -> Result<ProjectConfig, String> {
    let backend_url = BACKEND_URL.unwrap_or("http://127.0.0.1:8080/");
    let backend_url =
        Url::parse(backend_url).map_err(|e| format!("EQUIL_BACKEND_URL {backend_url:?}: {e}"))?;
    let keys = PUBLIC_KEYS
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(|key| {
            key.parse::<PublicKey>()
                .map_err(|e| format!("EQUIL_PUBLIC_KEYS: {e}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let language = match LANGUAGE.unwrap_or("en") {
        "en" => Lang::En,
        "ru" => Lang::Ru,
        other => return Err(format!("EQUIL_LANGUAGE {other:?}: expected en or ru")),
    };
    let build = BUILD.unwrap_or("0");
    let build = build
        .parse::<i64>()
        .map_err(|e| format!("EQUIL_BUILD {build:?}: {e}"))?;
    let name = PROJECT_NAME.unwrap_or("equilauncher");
    Ok(ProjectConfig {
        core: CoreConfig::new(name.to_owned(), backend_url, keys),
        build,
        language,
        branding: Branding::default(),
        ram_cap_mib: RAM_CAP_MIB,
        ram_share_percent: RAM_SHARE_PERCENT,
        hide_to_tray_default: true,
    })
}
