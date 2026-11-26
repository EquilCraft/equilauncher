// A release build on Windows is a GUI program: no console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

fn main() -> ExitCode {
    equil_prestarter::run(equil_prestarter::project!())
}
