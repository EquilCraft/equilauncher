//! Shared logging setup: stderr always, a log file only when asked for.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;

use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::FromEnvError;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::{SubscriberInitExt, TryInitError};
use tracing_subscriber::{EnvFilter, Registry, fmt};

#[derive(Debug, thiserror::Error)]
pub enum LoggingError {
    #[error("invalid RUST_LOG filter: {0}")]
    Filter(#[from] FromEnvError),
    #[error("cannot open log file {path}: {source}")]
    File {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("a global tracing subscriber is already installed: {0}")]
    AlreadyInstalled(#[from] TryInitError),
}

/// Keeps the non-blocking file writer alive; dropping it flushes the file.
#[must_use = "dropping the guard stops file logging and flushes it"]
pub struct LogGuard {
    _file: Option<WorkerGuard>,
}

/// Builds the subscriber: stderr layer always (`RUST_LOG`, default `info`),
/// plus an appending file layer when `log_file` is set.
pub fn subscriber(
    log_file: Option<&Path>,
) -> Result<(Box<dyn Subscriber + Send + Sync>, LogGuard), LoggingError> {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()?;
    build(log_file, filter)
}

/// Builds the subscriber and installs it as the global default.
pub fn init(log_file: Option<&Path>) -> Result<LogGuard, LoggingError> {
    let (subscriber, guard) = subscriber(log_file)?;
    subscriber.try_init()?;
    Ok(guard)
}

fn build(
    log_file: Option<&Path>,
    filter: EnvFilter,
) -> Result<(Box<dyn Subscriber + Send + Sync>, LogGuard), LoggingError> {
    let (file_layer, guard) = match log_file {
        Some(path) => {
            let (writer, guard) = tracing_appender::non_blocking(open_log_file(path)?);
            let layer = fmt::layer().with_ansi(false).with_writer(writer);
            (Some(layer), Some(guard))
        }
        None => (None, None),
    };
    let stderr_layer = fmt::layer().with_writer(io::stderr);
    // The filter is attached to the whole stack so both outputs share it.
    let subscriber = Registry::default()
        .with(file_layer)
        .with(stderr_layer)
        .with(filter);
    Ok((Box::new(subscriber), LogGuard { _file: guard }))
}

fn open_log_file(path: &Path) -> Result<fs::File, LoggingError> {
    let wrap = |source| LoggingError::File {
        path: path.display().to_string(),
        source,
    };
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(wrap)?;
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(wrap)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info_filter() -> EnvFilter {
        EnvFilter::new("info")
    }

    #[test]
    fn writes_to_file_and_flushes_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/logs/equil.log");
        let (sub, guard) = build(Some(&path), info_filter()).unwrap();
        tracing::subscriber::with_default(sub, || {
            tracing::info!("hello from the test");
            tracing::debug!("filtered out");
        });
        drop(guard);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("hello from the test"), "{text}");
        assert!(!text.contains("filtered out"), "{text}");
    }

    #[test]
    fn appends_to_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("equil.log");
        for msg in ["first run", "second run"] {
            let (sub, guard) = build(Some(&path), info_filter()).unwrap();
            tracing::subscriber::with_default(sub, || tracing::info!("{msg}"));
            drop(guard);
        }
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains("first run") && text.contains("second run"),
            "{text}"
        );
    }

    #[test]
    fn no_file_without_path() {
        let dir = tempfile::tempdir().unwrap();
        let (sub, guard) = build(None, info_filter()).unwrap();
        tracing::subscriber::with_default(sub, || tracing::info!("stderr only"));
        drop(guard);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn public_subscriber_builds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        let (_sub, _guard) = subscriber(Some(&path)).unwrap();
        assert!(path.exists());
    }

    #[test]
    fn unopenable_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // A directory cannot be opened as a log file.
        let err = build(Some(dir.path()), info_filter()).err();
        assert!(matches!(err, Some(LoggingError::File { .. })));
    }
}
