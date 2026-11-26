//! Checks `../launcher.toml` and compiles in what the prestarter draws.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    match equil_format::project::embed::prestarter_build_script(Path::new("../launcher.toml")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("launcher.toml: {error}");
            ExitCode::FAILURE
        }
    }
}
