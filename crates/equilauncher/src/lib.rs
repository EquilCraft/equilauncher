pub mod embedded;
pub mod logging;
pub mod project;

use std::process::ExitCode;

use equil_core::single_instance::{Request, Secondary};

/// Another launcher runs: asks it to show its window and exits. A failure to
/// reach it is only logged, so a second start never ends in an error. Logging
/// is set up by the caller.
pub fn show_running(secondary: &Secondary) -> ExitCode {
    let sent = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())
        .and_then(|runtime| {
            runtime
                .block_on(secondary.send(Request::Show))
                .map(|_| ())
                .map_err(|error| error.to_string())
        });
    if let Err(error) = sent {
        tracing::warn!("cannot ask the running launcher to show its window: {error}");
    }
    ExitCode::SUCCESS
}
