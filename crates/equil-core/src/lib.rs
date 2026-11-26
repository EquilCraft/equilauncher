//! The headless core of equilauncher: accounts, sync, verify and launch.

pub mod accounts;
pub mod alt;
pub mod assets;
mod atomic;
pub mod cancel;
pub mod clock;
pub mod config;
mod copy;
pub mod data_dir;
pub mod download;
pub mod game;
pub mod game_log;
pub mod games;
pub mod hooks;
pub mod instance;
pub mod launch;
pub mod locks;
pub mod prestarter;
pub mod settings;
pub mod single_instance;
pub mod skins;
pub mod sync;
pub mod verify;
