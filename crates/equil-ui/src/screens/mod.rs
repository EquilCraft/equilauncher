//! The screens. Each file owns one screen's state (`<Name>State`), the
//! `impl LauncherModel` block with its methods, and its render functions; the
//! shell in `app` calls them and needs no change when a screen fills in.

pub mod accounts;
pub mod demo;
pub mod login;
pub mod logs;
pub mod main_screen;
pub mod play;
pub mod settings;
pub mod start;
