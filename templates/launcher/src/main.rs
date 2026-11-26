// A release build on Windows is a GUI program: no console window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::process::ExitCode;

use equilauncher::Launcher;
use example_plugin::Example;

fn main() -> ExitCode {
    Launcher::new(equilauncher::project!())
        .plugin(Example)
        .run()
}
