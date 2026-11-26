//! The prestarter: installs and updates the launcher from a signed release.
//!
//! A project's prestarter crate is `equil_prestarter::run(equil_prestarter::project!())`.

pub mod app;
pub mod check;
pub mod config;
pub mod fetch;
pub mod flow;
pub mod install;
pub mod link;
pub mod model;
pub mod ui;

#[cfg(test)]
mod download_marks;
#[cfg(test)]
mod test_support;

pub use app::run;
/// The path `project!()` expands through, so the caller needs no dependency
/// on `equil-format`.
pub use equil_format::project as project_format;

/// What the project's build script compiled in: an
/// [`Embedded`](equil_format::project::Embedded) for [`run`]. The crate's
/// `build.rs` must call
/// `equil_format::project::embed::prestarter_build_script`.
#[macro_export]
macro_rules! project {
    () => {{
        use $crate::project_format as equil_project;
        include!(concat!(env!("OUT_DIR"), "/equil_project.rs"))
    }};
}
