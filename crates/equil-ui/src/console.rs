//! The text of the console views: the logs view and its copy read the same.
//! Game lines are shown exactly as printed; only the launcher's own events
//! carry a time (`HH:MM:SS`, then two spaces, then the text).

use equil_core::clock::local_hms;
use equil_core::game::{GameEvent, GameOutputLine, OutputStream};
use equil_core::game_log::GameLog;
use gpui::{App, SharedString};

use crate::i18n::{Arg, t_args};

/// Looks a string up by id and variables; `t_args` in the app, a bundle in tests.
type Lookup<'a> = &'a dyn Fn(&str, &[(&str, Arg)]) -> SharedString;

/// The message of an event, without its time.
pub fn event_text(event: GameEvent, cx: &App) -> SharedString {
    event_message(event, &|id, args| t_args(cx, id, args))
}

/// One line of the console as it reads on screen and in a copy: a game line
/// verbatim, an event as its time and its message.
pub fn line_text(line: &GameOutputLine, utc_offset_secs: i32, cx: &App) -> String {
    render_line(line, utc_offset_secs, &|id, args| t_args(cx, id, args))
}

/// The whole log, one line per line of [`line_text`].
pub fn log_text(log: &GameLog, utc_offset_secs: i32, cx: &App) -> String {
    render_log(&log.lines(), utc_offset_secs, &|id, args| {
        t_args(cx, id, args)
    })
}

fn event_message(event: GameEvent, lookup: Lookup<'_>) -> SharedString {
    match event {
        GameEvent::Started { .. } => lookup("logs-event-started", &[]),
        GameEvent::Exited { tampered: true, .. } => lookup("logs-event-tampered", &[]),
        GameEvent::Exited { stopped: true, .. } | GameEvent::Exited { code: Some(0), .. } => {
            lookup("logs-event-finished", &[])
        }
        GameEvent::Exited {
            code: Some(code), ..
        } => lookup(
            "logs-event-error",
            // A string, so the number is never formatted with separators.
            &[("code", Arg::from(code.to_string()))],
        ),
        GameEvent::Exited { code: None, .. } => lookup("logs-event-error-no-code", &[]),
    }
}

fn event_time(event: GameEvent) -> std::time::SystemTime {
    match event {
        GameEvent::Started { at } | GameEvent::Exited { at, .. } => at,
    }
}

fn render_line(line: &GameOutputLine, utc_offset_secs: i32, lookup: Lookup<'_>) -> String {
    match line.stream {
        OutputStream::Stdout | OutputStream::Stderr => line.line.clone(),
        OutputStream::Event(event) => format!(
            "{}  {}",
            local_hms(event_time(event), utc_offset_secs),
            event_message(event, lookup)
        ),
    }
}

fn render_log(lines: &[GameOutputLine], utc_offset_secs: i32, lookup: Lookup<'_>) -> String {
    lines
        .iter()
        .map(|line| render_line(line, utc_offset_secs, lookup))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::i18n::{Lang, Localizer};

    const HOUR: i32 = 3600;

    /// 2024-03-01 23:30:15 UTC.
    fn at() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_709_335_815)
    }

    fn game(stream: OutputStream, text: &str) -> GameOutputLine {
        GameOutputLine {
            stream,
            line: text.to_string(),
        }
    }

    fn event(event: GameEvent) -> GameOutputLine {
        GameOutputLine {
            stream: OutputStream::Event(event),
            line: String::new(),
        }
    }

    fn exited(code: Option<i32>, stopped: bool, tampered: bool) -> GameEvent {
        GameEvent::Exited {
            at: at(),
            code,
            stopped,
            tampered,
        }
    }

    fn line(localizer: &Localizer, line: &GameOutputLine, offset: i32) -> String {
        render_line(line, offset, &|id, args| localizer.get_args(id, args))
    }

    #[test]
    fn game_lines_stay_unchanged() {
        let en = Localizer::new(Lang::En);
        for text in [
            "",
            "[main/INFO]: hi",
            "  indented  ",
            "14:02:11 looks like a time",
        ] {
            for stream in [OutputStream::Stdout, OutputStream::Stderr] {
                assert_eq!(line(&en, &game(stream, text), 3 * HOUR), text);
            }
        }
    }

    #[test]
    fn events_read_with_their_time_in_both_languages() {
        let cases = [
            (
                GameEvent::Started { at: at() },
                "Game started",
                "Игра запущена",
            ),
            (
                exited(Some(0), false, false),
                "Game finished",
                "Игра завершена",
            ),
            (exited(None, true, false), "Game finished", "Игра завершена"),
            (
                exited(Some(137), true, false),
                "Game finished",
                "Игра завершена",
            ),
            (
                exited(Some(1), false, false),
                "The game closed with an error, code 1",
                "Игра закрылась с ошибкой, код 1",
            ),
            (
                exited(Some(-1_073_740_791), false, false),
                "The game closed with an error, code -1073740791",
                "Игра закрылась с ошибкой, код -1073740791",
            ),
            (
                exited(None, false, false),
                "The game closed with an error",
                "Игра закрылась с ошибкой",
            ),
            (
                exited(Some(1), false, true),
                "The game was stopped",
                "Игра остановлена",
            ),
            (
                exited(Some(0), true, true),
                "The game was stopped",
                "Игра остановлена",
            ),
        ];
        let en = Localizer::new(Lang::En);
        let ru = Localizer::new(Lang::Ru);
        for (ev, want_en, want_ru) in cases {
            assert_eq!(
                line(&en, &event(ev), 3 * HOUR),
                format!("02:30:15  {want_en}")
            );
            assert_eq!(
                line(&ru, &event(ev), -5 * HOUR),
                format!("18:30:15  {want_ru}")
            );
            assert_eq!(
                line(&ru, &event(ev), 3 * HOUR),
                format!("02:30:15  {want_ru}")
            );
            assert_eq!(
                line(&en, &event(ev), -5 * HOUR),
                format!("18:30:15  {want_en}")
            );
        }
    }

    #[test]
    fn the_log_joins_its_lines_with_newlines() {
        let ru = Localizer::new(Lang::Ru);
        let lines = [
            event(GameEvent::Started { at: at() }),
            game(OutputStream::Stdout, "out"),
            game(OutputStream::Stderr, "err"),
            event(exited(Some(1), false, false)),
        ];
        let text = render_log(&lines, 3 * HOUR, &|id, args| ru.get_args(id, args));
        assert_eq!(
            text,
            "02:30:15  Игра запущена\nout\nerr\n02:30:15  Игра закрылась с ошибкой, код 1"
        );
        assert_eq!(render_log(&[], 0, &|id, args| ru.get_args(id, args)), "");
    }
}
