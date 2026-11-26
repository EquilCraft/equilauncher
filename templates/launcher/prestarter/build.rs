//! Checks `../launcher.toml` and the branding files and compiles them in.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    match equil_format::project::embed::build_script(Path::new("../launcher.toml")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("launcher.toml: {error}");
            ExitCode::FAILURE
        }
    }
}
