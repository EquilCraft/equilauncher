//! The prestarter: installs and updates the launcher from a signed release.

pub mod check;
pub mod config;
pub mod fetch;
pub mod flow;
pub mod install;
pub mod link;
pub mod model;
pub mod ui;

#[cfg(test)]
mod test_support;
