//! Hooks that let a project build change how the game starts.

use std::path::Path;

use crate::accounts::AccountInfo;
use equil_format::manifest::Manifest;

use crate::launch::CommandSpec;

/// What a launch hook may look at: the run that is about to start.
#[derive(Debug, Clone, Copy)]
pub struct LaunchInfo<'a> {
    pub profile_id: &'a str,
    pub account: &'a AccountInfo,
    pub manifest: &'a Manifest,
    /// The client directory the game runs from (an alt copy's directory when
    /// the run uses one).
    pub game_dir: &'a Path,
}

/// Runs right after the command line is built, on the thread that drives the
/// launch (a tokio worker), before the game spawns. It must not block for
/// long. Hooks of one instance run in the order they were added.
pub trait LaunchHook: Send + Sync {
    fn pre_launch(&self, info: &LaunchInfo<'_>, command: &mut CommandSpec);
}
