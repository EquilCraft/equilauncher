//! The in-memory console of one game: the last lines it printed.
//!
//! Only debug mode keeps a console. The lines live in memory only, never in a
//! file or in `tracing`, and dropping the last handle clears them.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;

use crate::game::GameOutputLine;

/// The most lines a console keeps.
pub const DEFAULT_MAX_LINES: usize = 5_000;
/// The most bytes (the sum of `line.len()`) a console keeps.
pub const DEFAULT_MAX_BYTES: usize = 2 * 1024 * 1024;

/// A handle to one shared, bounded buffer of game output lines.
#[derive(Clone)]
pub struct GameLog {
    shared: Arc<Shared>,
}

struct Shared {
    max_lines: usize,
    max_bytes: usize,
    state: Mutex<State>,
    /// The number of lines ever pushed.
    pushed: watch::Sender<u64>,
}

#[derive(Default)]
struct State {
    lines: VecDeque<GameOutputLine>,
    bytes: usize,
    /// The number of lines ever pushed; the kept lines are the last
    /// `lines.len()` of them.
    pushed: u64,
}

impl Default for GameLog {
    fn default() -> Self {
        Self::new()
    }
}

impl GameLog {
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_LINES, DEFAULT_MAX_BYTES)
    }

    pub fn with_limits(max_lines: usize, max_bytes: usize) -> Self {
        Self {
            shared: Arc::new(Shared {
                max_lines,
                max_bytes,
                state: Mutex::new(State::default()),
                pushed: watch::channel(0).0,
            }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a line. A line longer than the byte limit is cut at a char
    /// boundary; then the oldest lines go until both limits hold.
    pub fn push(&self, mut line: GameOutputLine) {
        let max_bytes = self.shared.max_bytes;
        if line.line.len() > max_bytes {
            let mut end = max_bytes;
            while !line.line.is_char_boundary(end) {
                end -= 1;
            }
            line.line.truncate(end);
        }
        let mut state = self.state();
        state.bytes += line.line.len();
        state.lines.push_back(line);
        state.pushed += 1;
        while state.lines.len() > self.shared.max_lines || state.bytes > max_bytes {
            let Some(old) = state.lines.pop_front() else {
                break;
            };
            state.bytes -= old.line.len();
        }
        // Sent under the lock so the totals arrive in order. Works with no
        // receivers.
        self.shared.pushed.send_replace(state.pushed);
    }

    /// The kept lines, oldest first.
    pub fn lines(&self) -> Vec<GameOutputLine> {
        self.state().lines.iter().cloned().collect()
    }

    /// The kept lines after the first `seen` pushed ones, and the pushed
    /// total. A `seen` beyond the total gives no lines.
    pub fn since(&self, seen: u64) -> (Vec<GameOutputLine>, u64) {
        let state = self.state();
        let kept = state.lines.len();
        // `kept` is bounded by memory, so it fits in `u64`.
        let first_kept = state.pushed - kept as u64;
        let skip = usize::try_from(seen.saturating_sub(first_kept)).unwrap_or(usize::MAX);
        let lines = state.lines.iter().skip(skip).cloned().collect();
        (lines, state.pushed)
    }

    /// Receives the pushed total whenever it changes.
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.shared.pushed.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::OutputStream;

    fn out(text: &str) -> GameOutputLine {
        GameOutputLine {
            stream: OutputStream::Stdout,
            line: text.to_owned(),
        }
    }

    fn texts(lines: &[GameOutputLine]) -> Vec<&str> {
        lines.iter().map(|l| l.line.as_str()).collect()
    }

    #[test]
    fn an_empty_log_has_no_lines() {
        let log = GameLog::new();
        assert!(log.lines().is_empty());
        assert_eq!(log.since(0), (Vec::new(), 0));
    }

    #[test]
    fn lines_keep_their_order_and_stream() {
        let log = GameLog::new();
        log.push(out("a"));
        log.push(GameOutputLine {
            stream: OutputStream::Stderr,
            line: "b".to_owned(),
        });
        let lines = log.lines();
        assert_eq!(texts(&lines), ["a", "b"]);
        assert_eq!(lines[1].stream, OutputStream::Stderr);
    }

    #[test]
    fn the_oldest_lines_go_when_there_are_too_many() {
        let log = GameLog::with_limits(3, usize::MAX);
        for text in ["1", "2", "3", "4", "5"] {
            log.push(out(text));
        }
        assert_eq!(texts(&log.lines()), ["3", "4", "5"]);
    }

    #[test]
    fn the_oldest_lines_go_when_there_are_too_many_bytes() {
        let log = GameLog::with_limits(100, 6);
        for text in ["aaa", "bb", "c", "dddd"] {
            log.push(out(text));
        }
        // 3 + 2 + 1 fit; "dddd" pushes out "aaa" and "bb" (1 + 4 = 5 <= 6).
        assert_eq!(texts(&log.lines()), ["c", "dddd"]);
    }

    #[test]
    fn a_too_long_line_is_cut_at_a_char_boundary_and_kept() {
        let log = GameLog::with_limits(10, 5);
        // Each letter is 2 bytes; 5 bytes cut inside the third one.
        log.push(out("привет"));
        assert_eq!(texts(&log.lines()), ["пр"]);
    }

    #[test]
    fn since_returns_only_kept_lines_after_eviction() {
        let log = GameLog::with_limits(3, usize::MAX);
        for text in ["1", "2", "3", "4", "5"] {
            log.push(out(text));
        }
        let (lines, total) = log.since(0);
        assert_eq!((texts(&lines), total), (vec!["3", "4", "5"], 5));
        let (lines, total) = log.since(3);
        assert_eq!((texts(&lines), total), (vec!["4", "5"], 5));
        let (lines, total) = log.since(5);
        assert_eq!((lines.len(), total), (0, 5));
        let (lines, total) = log.since(9);
        assert_eq!((lines.len(), total), (0, 5));
    }

    #[test]
    fn subscribers_see_the_total_change() {
        let log = GameLog::new();
        // Pushing with nobody subscribed works.
        log.push(out("early"));
        let mut rx = log.subscribe();
        assert_eq!(*rx.borrow_and_update(), 1);
        assert!(!rx.has_changed().unwrap_or(false));
        log.push(out("late"));
        assert!(rx.has_changed().unwrap_or(false));
        assert_eq!(*rx.borrow_and_update(), 2);
    }

    #[test]
    fn clones_share_one_buffer() {
        let log = GameLog::new();
        let other = log.clone();
        other.push(out("x"));
        assert_eq!(texts(&log.lines()), ["x"]);
    }
}
