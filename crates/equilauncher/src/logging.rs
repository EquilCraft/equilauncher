//! Shared logging setup: stderr always, a log file only when asked for, and
//! this run's log in memory when a [`GameLog`] is given.

use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::time::SystemTime;

use equil_core::clock::local_datetime;
use equil_core::game::{GameOutputLine, OutputStream};
use equil_core::game_log::GameLog;

use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::filter::FromEnvError;
use tracing_subscriber::fmt;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::time::FormatTime;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::{SubscriberInitExt, TryInitError};
use tracing_subscriber::{EnvFilter, Registry};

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

/// Stamps lines with `YYYY-MM-DD HH:MM:SS` at a fixed offset from UTC.
#[derive(Clone, Copy)]
struct LocalTime {
    offset_secs: i32,
}

impl FormatTime for LocalTime {
    fn format_time(&self, w: &mut Writer<'_>) -> std::fmt::Result {
        w.write_str(&local_datetime(SystemTime::now(), self.offset_secs))
    }
}

/// Feeds the formatted events to a [`GameLog`], one line each.
struct RunLogWriter {
    log: GameLog,
}

/// Collects one event and pushes its lines when dropped.
struct RunLogLines {
    log: GameLog,
    buf: Vec<u8>,
}

impl io::Write for RunLogLines {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for RunLogLines {
    fn drop(&mut self) {
        for line in String::from_utf8_lossy(&self.buf).lines() {
            self.log.push(GameOutputLine {
                stream: OutputStream::Stdout,
                line: line.to_owned(),
            });
        }
    }
}

impl<'a> MakeWriter<'a> for RunLogWriter {
    type Writer = RunLogLines;

    fn make_writer(&'a self) -> Self::Writer {
        RunLogLines {
            log: self.log.clone(),
            buf: Vec::new(),
        }
    }
}

/// Builds the subscriber: stderr layer always (`RUST_LOG`, default `info`),
/// plus an appending file layer when `log_file` is set and a layer filling
/// `run_log` with the same lines as stderr, without colors. All of them stamp
/// lines with the local time at `utc_offset_secs`.
pub fn subscriber(
    log_file: Option<&Path>,
    run_log: Option<&GameLog>,
    utc_offset_secs: i32,
) -> Result<(Box<dyn Subscriber + Send + Sync>, LogGuard), LoggingError> {
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env()?;
    build(log_file, run_log, utc_offset_secs, filter)
}

/// Builds the subscriber and installs it as the global default.
pub fn init(
    log_file: Option<&Path>,
    run_log: Option<&GameLog>,
    utc_offset_secs: i32,
) -> Result<LogGuard, LoggingError> {
    let (subscriber, guard) = subscriber(log_file, run_log, utc_offset_secs)?;
    subscriber.try_init()?;
    Ok(guard)
}

fn build(
    log_file: Option<&Path>,
    run_log: Option<&GameLog>,
    utc_offset_secs: i32,
    filter: EnvFilter,
) -> Result<(Box<dyn Subscriber + Send + Sync>, LogGuard), LoggingError> {
    let timer = LocalTime {
        offset_secs: utc_offset_secs,
    };
    let (file_layer, guard) = match log_file {
        Some(path) => {
            let (writer, guard) = tracing_appender::non_blocking(open_log_file(path)?);
            let layer = fmt::layer()
                .with_ansi(false)
                .with_timer(timer)
                .with_writer(writer);
            (Some(layer), Some(guard))
        }
        None => (None, None),
    };
    let run_layer = run_log.map(|log| {
        fmt::layer()
            .with_ansi(false)
            .with_timer(timer)
            .with_writer(RunLogWriter { log: log.clone() })
    });
    let stderr_layer = fmt::layer().with_timer(timer).with_writer(io::stderr);
    // The filter is attached to the whole stack so all outputs share it.
    let subscriber = Registry::default()
        .with(file_layer)
        .with(run_layer)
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
        let (sub, guard) = build(Some(&path), None, 0, info_filter()).unwrap();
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
            let (sub, guard) = build(Some(&path), None, 0, info_filter()).unwrap();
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
        let (sub, guard) = build(None, None, 0, info_filter()).unwrap();
        tracing::subscriber::with_default(sub, || tracing::info!("stderr only"));
        drop(guard);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn public_subscriber_builds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        let (_sub, _guard) = subscriber(Some(&path), None, 0).unwrap();
        assert!(path.exists());
    }

    #[test]
    fn unopenable_file_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        // A directory cannot be opened as a log file.
        let err = build(Some(dir.path()), None, 0, info_filter()).err();
        assert!(matches!(err, Some(LoggingError::File { .. })));
    }

    fn texts(log: &GameLog) -> Vec<String> {
        log.lines().into_iter().map(|l| l.line).collect()
    }

    #[test]
    fn an_info_event_reaches_the_run_log_with_local_time() {
        let offset = 5 * 3600 + 1800;
        let log = GameLog::new();
        let (sub, guard) = build(None, Some(&log), offset, info_filter()).unwrap();
        let before = local_datetime(SystemTime::now(), offset);
        tracing::subscriber::with_default(sub, || {
            tracing::info!("hello run log");
            tracing::debug!("filtered out");
        });
        let after = local_datetime(SystemTime::now(), offset);
        drop(guard);

        let lines = log.lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!(lines[0].stream, OutputStream::Stdout);
        let line = &lines[0].line;
        assert!(line.contains("hello run log"), "{line}");
        assert!(!line.contains('\u{1b}'), "{line}");
        let stamp = &line[..19];
        assert!(
            stamp == before || stamp == after,
            "{stamp} {before} {after}"
        );
    }

    #[test]
    fn a_multi_line_message_gives_several_lines() {
        let log = GameLog::new();
        let (sub, _guard) = build(None, Some(&log), 0, info_filter()).unwrap();
        tracing::subscriber::with_default(sub, || tracing::info!("first\nsecond\nthird"));
        let lines = texts(&log);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[0].ends_with("first"), "{lines:?}");
        assert_eq!(lines[1], "second");
        assert_eq!(lines[2], "third");
    }

    #[test]
    fn the_file_gets_the_local_time_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("equil.log");
        let (sub, guard) = build(Some(&path), None, 3600, info_filter()).unwrap();
        let before = local_datetime(SystemTime::now(), 3600);
        tracing::subscriber::with_default(sub, || tracing::info!("stamped"));
        let after = local_datetime(SystemTime::now(), 3600);
        drop(guard);
        let text = fs::read_to_string(&path).unwrap();
        let stamp = &text[..19];
        assert!(stamp == before || stamp == after, "{text}");
    }
}
