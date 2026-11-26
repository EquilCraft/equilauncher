//! The prestarter's own texts and number formats, per language.

use crate::model::{Failure, Lang, Progress};

const KIB: u64 = 1024;
const MIB: u64 = KIB * 1024;
const GIB: u64 = MIB * 1024;

/// A size unit: the divisor and its label in each language.
struct Unit {
    bytes: u64,
    en: &'static str,
    ru: &'static str,
}

const UNITS: [Unit; 4] = [
    Unit {
        bytes: 1,
        en: "B",
        ru: "Б",
    },
    Unit {
        bytes: KIB,
        en: "KB",
        ru: "КБ",
    },
    Unit {
        bytes: MIB,
        en: "MB",
        ru: "МБ",
    },
    Unit {
        bytes: GIB,
        en: "GB",
        ru: "ГБ",
    },
];

/// The largest unit that keeps `bytes` at 1.0 or more; bytes for anything
/// smaller than a kilobyte.
fn unit_for(bytes: u64) -> &'static Unit {
    UNITS
        .iter()
        .rev()
        .find(|u| bytes >= u.bytes)
        .unwrap_or(&UNITS[0])
}

fn label(unit: &Unit, lang: Lang) -> &'static str {
    match lang {
        Lang::En => unit.en,
        Lang::Ru => unit.ru,
    }
}

fn decimal_separator(lang: Lang) -> char {
    match lang {
        Lang::En => '.',
        Lang::Ru => ',',
    }
}

/// `bytes` in `unit` with one decimal, rounded to nearest; whole bytes have none.
fn amount(bytes: u64, unit: &Unit, lang: Lang) -> String {
    if unit.bytes == 1 {
        return bytes.to_string();
    }
    // u128 so that a huge `bytes` cannot overflow the rounding.
    let tenths = (u128::from(bytes) * 10 + u128::from(unit.bytes) / 2) / u128::from(unit.bytes);
    format!("{}{}{}", tenths / 10, decimal_separator(lang), tenths % 10)
}

/// A size on its own, e.g. `24,0 МБ` / `24.0 MB`.
pub fn format_size(bytes: u64, lang: Lang) -> String {
    let unit = unit_for(bytes);
    format!("{} {}", amount(bytes, unit, lang), label(unit, lang))
}

/// A speed, e.g. `3,2 МБ/с` / `3.2 MB/s`.
pub fn format_speed(bytes_per_sec: u64, lang: Lang) -> String {
    let suffix = match lang {
        Lang::En => "/s",
        Lang::Ru => "/с",
    };
    format!("{}{suffix}", format_size(bytes_per_sec, lang))
}

/// Whole percent done, 0 while the total is unknown, never above 100.
pub fn percent(p: &Progress) -> u8 {
    if p.total == 0 {
        return 0;
    }
    let pct = (u128::from(p.done) * 100 / u128::from(p.total)).min(100);
    u8::try_from(pct).unwrap_or(100)
}

/// The share of the bar to fill, 0.0 to 1.0.
pub fn fraction(p: &Progress) -> f32 {
    if p.total == 0 {
        return 0.0;
    }
    (p.done as f64 / p.total as f64).clamp(0.0, 1.0) as f32
}

/// The percentage inside the bar: `62 %` in Russian (no-break space), `62%` in English.
pub fn percent_text(p: &Progress, lang: Lang) -> String {
    match lang {
        Lang::En => format!("{}%", percent(p)),
        Lang::Ru => format!("{}\u{a0}%", percent(p)),
    }
}

/// The line under the bar: `14,9 из 24,0 МБ   3,2 МБ/с`. Empty while the
/// total is unknown; the speed is left out until there is one.
pub fn progress_numbers(p: &Progress, lang: Lang) -> String {
    if p.total == 0 {
        return String::new();
    }
    let unit = unit_for(p.total);
    let of = match lang {
        Lang::En => "of",
        Lang::Ru => "из",
    };
    let mut line = format!(
        "{} {of} {} {}",
        amount(p.done, unit, lang),
        amount(p.total, unit, lang),
        label(unit, lang)
    );
    if p.bytes_per_sec > 0 {
        line.push_str("   ");
        line.push_str(&format_speed(p.bytes_per_sec, lang));
    }
    line
}

pub fn downloading(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "Downloading the launcher",
        Lang::Ru => "Загрузка лаунчера",
    }
}

pub fn failed_title(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "Could not download the launcher",
        Lang::Ru => "Не удалось загрузить лаунчер",
    }
}

pub fn failure_body(failure: Failure, lang: Lang) -> &'static str {
    match (failure, lang) {
        (Failure::Damaged, Lang::En) => "The file was damaged during download. Try again.",
        (Failure::Damaged, Lang::Ru) => "Файл повредился при загрузке. Попробуйте ещё раз.",
        (Failure::Unavailable, Lang::En) => "Check your internet connection and try again.",
        (Failure::Unavailable, Lang::Ru) => {
            "Проверьте подключение к интернету и попробуйте ещё раз."
        }
    }
}

pub fn close_label(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "Close",
        Lang::Ru => "Закрыть",
    }
}

pub fn retry_label(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "Retry",
        Lang::Ru => "Повторить",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(done: u64, total: u64, bytes_per_sec: u64) -> Progress {
        Progress {
            done,
            total,
            bytes_per_sec,
        }
    }

    #[test]
    fn sizes_pick_a_unit_and_follow_the_language() {
        assert_eq!(format_size(0, Lang::En), "0 B");
        assert_eq!(format_size(1023, Lang::Ru), "1023 Б");
        assert_eq!(format_size(1024, Lang::En), "1.0 KB");
        assert_eq!(format_size(1536, Lang::Ru), "1,5 КБ");
        assert_eq!(format_size(25_165_824, Lang::Ru), "24,0 МБ");
        assert_eq!(format_size(25_165_824, Lang::En), "24.0 MB");
        assert_eq!(format_size(3 * GIB, Lang::En), "3.0 GB");
        assert_eq!(format_size(u64::MAX, Lang::En), "17179869184.0 GB");
    }

    #[test]
    fn speeds_carry_the_per_second_suffix() {
        assert_eq!(format_speed(3_355_443, Lang::Ru), "3,2 МБ/с");
        assert_eq!(format_speed(3_355_443, Lang::En), "3.2 MB/s");
        assert_eq!(format_speed(512, Lang::En), "512 B/s");
    }

    #[test]
    fn percent_floors_and_clamps() {
        assert_eq!(percent(&progress(0, 0, 0)), 0);
        assert_eq!(percent(&progress(5, 0, 0)), 0);
        assert_eq!(percent(&progress(1, 3, 0)), 33);
        assert_eq!(percent(&progress(2, 3, 0)), 66);
        assert_eq!(percent(&progress(99, 100, 0)), 99);
        assert_eq!(percent(&progress(150, 100, 0)), 100);
        assert_eq!(percent(&progress(u64::MAX, u64::MAX, 0)), 100);
        assert_eq!(fraction(&progress(1, 4, 0)), 0.25);
        assert_eq!(fraction(&progress(9, 4, 0)), 1.0);
        assert_eq!(fraction(&progress(1, 0, 0)), 0.0);
    }

    #[test]
    fn percent_text_follows_the_language() {
        let p = progress(62, 100, 0);
        assert_eq!(percent_text(&p, Lang::Ru), "62\u{a0}%");
        assert_eq!(percent_text(&p, Lang::En), "62%");
    }

    #[test]
    fn numbers_line_matches_the_mockup() {
        let p = progress(15_623_373, 25_165_824, 3_355_443);
        assert_eq!(progress_numbers(&p, Lang::Ru), "14,9 из 24,0 МБ   3,2 МБ/с");
        assert_eq!(progress_numbers(&p, Lang::En), "14.9 of 24.0 MB   3.2 MB/s");
    }

    #[test]
    fn numbers_line_leaves_out_what_is_unknown() {
        assert_eq!(progress_numbers(&progress(0, 0, 0), Lang::En), "");
        assert_eq!(
            progress_numbers(&progress(0, 2048, 0), Lang::En),
            "0.0 of 2.0 KB"
        );
        assert_eq!(
            progress_numbers(&progress(10, 900, 5), Lang::Ru),
            "10 из 900 Б   5 Б/с"
        );
    }

    #[test]
    fn failure_bodies_differ_per_failure_and_language() {
        assert_eq!(
            failure_body(Failure::Damaged, Lang::Ru),
            "Файл повредился при загрузке. Попробуйте ещё раз."
        );
        assert_eq!(
            failure_body(Failure::Unavailable, Lang::Ru),
            "Проверьте подключение к интернету и попробуйте ещё раз."
        );
        assert_ne!(
            failure_body(Failure::Damaged, Lang::En),
            failure_body(Failure::Unavailable, Lang::En)
        );
        assert_eq!(failed_title(Lang::Ru), "Не удалось загрузить лаунчер");
        assert_eq!(downloading(Lang::Ru), "Загрузка лаунчера");
        assert_eq!(close_label(Lang::Ru), "Закрыть");
        assert_eq!(retry_label(Lang::Ru), "Повторить");
    }
}
