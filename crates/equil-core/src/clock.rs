//! Local time for the launcher's own log lines. Game output is never stamped.

use std::time::{SystemTime, UNIX_EPOCH};

use time::{OffsetDateTime, UtcOffset};

/// The local UTC offset in seconds, or 0 (UTC) when it cannot be determined.
///
/// On unix the `time` crate refuses to read the offset once other threads
/// exist, so call this in `main` before starting any.
pub fn local_offset_secs() -> i32 {
    UtcOffset::current_local_offset()
        .map(UtcOffset::whole_seconds)
        .unwrap_or(0)
}

fn shifted(at: SystemTime, offset_secs: i32) -> OffsetDateTime {
    let unix = match at.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_secs()).map_or(i64::MIN, |s| -s),
    };
    let local = unix.saturating_add(i64::from(offset_secs));
    OffsetDateTime::from_unix_timestamp(local).unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

/// `HH:MM:SS` of `at` at the given offset from UTC.
pub fn local_hms(at: SystemTime, offset_secs: i32) -> String {
    let t = shifted(at, offset_secs);
    format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())
}

/// `YYYY-MM-DD HH:MM:SS` of `at` at the given offset from UTC.
pub fn local_datetime(at: SystemTime, offset_secs: i32) -> String {
    let t = shifted(at, offset_secs);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// 2024-03-01 23:30:15 UTC.
    fn at() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_709_335_815)
    }

    #[test]
    fn utc() {
        assert_eq!(local_hms(at(), 0), "23:30:15");
        assert_eq!(local_datetime(at(), 0), "2024-03-01 23:30:15");
    }

    #[test]
    fn east_of_utc_crosses_midnight_forward() {
        assert_eq!(local_hms(at(), 3 * 3600), "02:30:15");
        assert_eq!(local_datetime(at(), 3 * 3600), "2024-03-02 02:30:15");
    }

    #[test]
    fn west_of_utc_crosses_midnight_back() {
        let early = UNIX_EPOCH + Duration::from_secs(1_709_335_815 - 20 * 3600);
        // 03:30:15 UTC on 2024-03-01 is 22:30:15 the day before at -5 h.
        assert_eq!(local_hms(early, -5 * 3600), "22:30:15");
        assert_eq!(local_datetime(early, -5 * 3600), "2024-02-29 22:30:15");
        assert_eq!(local_datetime(at(), -5 * 3600), "2024-03-01 18:30:15");
    }

    #[test]
    fn leap_day_and_year_end() {
        let t = UNIX_EPOCH + Duration::from_secs(1_704_067_199); // 2023-12-31 23:59:59
        assert_eq!(local_datetime(t, 0), "2023-12-31 23:59:59");
        assert_eq!(local_datetime(t, 1), "2024-01-01 00:00:00");
    }

    #[test]
    fn before_the_epoch() {
        let t = UNIX_EPOCH - Duration::from_secs(1);
        assert_eq!(local_datetime(t, 0), "1969-12-31 23:59:59");
    }
}
