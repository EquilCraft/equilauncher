//! Fluent strings in English and Russian, and the number formats of §3.6.
//!
//! The UI language comes from the project's config (M8); the launcher never
//! follows the OS locale. The bundle is not `Send`, so it lives in a GPUI
//! global and is only touched from the main thread.

use std::cell::RefCell;
use std::collections::HashSet;

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource, FluentValue};
use gpui::{App, Global, SharedString};
use unic_langid::LanguageIdentifier;

/// The UI languages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lang {
    #[default]
    En,
    Ru,
}

impl Lang {
    /// The BCP 47 code.
    pub const fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::Ru => "ru",
        }
    }

    fn langid(self) -> LanguageIdentifier {
        // The codes above are valid; the default (`und`) is never reached.
        self.code().parse().unwrap_or_default()
    }
}

/// The `.ftl` files of every language, in the order of the design: one per
/// screen group.
pub const FTL_FILES: [&str; 11] = [
    "common", "frame", "start", "demo", "login", "main", "play", "accounts", "logs", "settings",
    "tray",
];

macro_rules! ftl_sources {
    ($lang:literal) => {
        [
            (
                "common",
                include_str!(concat!("../locales/", $lang, "/common.ftl")),
            ),
            (
                "frame",
                include_str!(concat!("../locales/", $lang, "/frame.ftl")),
            ),
            (
                "start",
                include_str!(concat!("../locales/", $lang, "/start.ftl")),
            ),
            (
                "demo",
                include_str!(concat!("../locales/", $lang, "/demo.ftl")),
            ),
            (
                "login",
                include_str!(concat!("../locales/", $lang, "/login.ftl")),
            ),
            (
                "main",
                include_str!(concat!("../locales/", $lang, "/main.ftl")),
            ),
            (
                "play",
                include_str!(concat!("../locales/", $lang, "/play.ftl")),
            ),
            (
                "accounts",
                include_str!(concat!("../locales/", $lang, "/accounts.ftl")),
            ),
            (
                "logs",
                include_str!(concat!("../locales/", $lang, "/logs.ftl")),
            ),
            (
                "settings",
                include_str!(concat!("../locales/", $lang, "/settings.ftl")),
            ),
            (
                "tray",
                include_str!(concat!("../locales/", $lang, "/tray.ftl")),
            ),
        ]
    };
}

/// The compiled-in `(file name, text)` pairs of a language.
pub fn sources(lang: Lang) -> [(&'static str, &'static str); 11] {
    match lang {
        Lang::En => ftl_sources!("en"),
        Lang::Ru => ftl_sources!("ru"),
    }
}

/// A value for a Fluent variable.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Str(SharedString),
    Num(i64),
}

impl From<&str> for Arg {
    fn from(s: &str) -> Self {
        Arg::Str(SharedString::from(s.to_string()))
    }
}

impl From<String> for Arg {
    fn from(s: String) -> Self {
        Arg::Str(SharedString::from(s))
    }
}

impl From<i64> for Arg {
    fn from(n: i64) -> Self {
        Arg::Num(n)
    }
}

/// The strings of one language.
pub struct Localizer {
    lang: Lang,
    bundle: FluentBundle<FluentResource>,
    /// Ids already reported missing, so each is warned about once.
    warned: RefCell<HashSet<String>>,
}

impl Global for Localizer {}

impl Localizer {
    /// The compiled-in strings of `lang`.
    pub fn new(lang: Lang) -> Self {
        let texts: Vec<&str> = sources(lang).iter().map(|(_, text)| *text).collect();
        Self::from_texts(lang, &texts)
    }

    /// A localizer over the given `.ftl` texts (tests, and `new`).
    pub fn from_texts(lang: Lang, texts: &[&str]) -> Self {
        let mut bundle = FluentBundle::new(vec![lang.langid()]);
        bundle.set_use_isolating(false);
        for text in texts {
            // A broken file keeps the entries that did parse.
            let resource = match FluentResource::try_new((*text).to_string()) {
                Ok(resource) => resource,
                Err((resource, errors)) => {
                    tracing::warn!(?errors, "ftl file has syntax errors");
                    resource
                }
            };
            if let Err(errors) = bundle.add_resource(resource) {
                tracing::warn!(?errors, "ftl file overrides earlier ids");
            }
        }
        Self {
            lang,
            bundle,
            warned: RefCell::new(HashSet::new()),
        }
    }

    pub fn lang(&self) -> Lang {
        self.lang
    }

    /// Whether the bundle has a message with this id.
    pub fn has(&self, id: &str) -> bool {
        self.bundle.has_message(id)
    }

    /// The string for `id`; the id itself (with one warning) if it is missing.
    pub fn get(&self, id: &str) -> SharedString {
        self.get_args(id, &[])
    }

    /// Like [`get`](Self::get), with variables.
    pub fn get_args(&self, id: &str, args: &[(&str, Arg)]) -> SharedString {
        let Some(pattern) = self.bundle.get_message(id).and_then(|m| m.value()) else {
            if self.warned.borrow_mut().insert(id.to_string()) {
                tracing::warn!(id, lang = self.lang.code(), "missing string");
            }
            return SharedString::from(id.to_string());
        };
        let fluent_args = (!args.is_empty()).then(|| {
            let mut fluent_args = FluentArgs::new();
            for (name, arg) in args {
                let value = match arg {
                    Arg::Str(s) => FluentValue::String(s.to_string().into()),
                    Arg::Num(n) => FluentValue::from(*n),
                };
                fluent_args.set(*name, value);
            }
            fluent_args
        });
        let mut errors = Vec::new();
        let text = self
            .bundle
            .format_pattern(pattern, fluent_args.as_ref(), &mut errors);
        if !errors.is_empty() {
            tracing::warn!(id, ?errors, "string formatting errors");
        }
        SharedString::from(text.into_owned())
    }
}

/// Installs the strings of `lang` as the UI language.
pub fn init(cx: &mut App, lang: Lang) {
    cx.set_global(Localizer::new(lang));
}

/// The string for `id`. Before [`init`] it returns the id.
pub fn t(cx: &App, id: &str) -> SharedString {
    t_args(cx, id, &[])
}

/// The string for `id` with variables.
pub fn t_args(cx: &App, id: &str, args: &[(&str, Arg)]) -> SharedString {
    match cx.try_global::<Localizer>() {
        Some(localizer) => localizer.get_args(id, args),
        None => SharedString::from(id.to_string()),
    }
}

const UNITS_EN: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
const UNITS_RU: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];

/// A size with binary units and one decimal: "301.4 MB" / "301,4 МБ".
/// Under 1 KiB it is whole bytes.
pub fn format_size(bytes: u64, lang: Lang) -> String {
    let (units, sep) = match lang {
        Lang::En => (&UNITS_EN, '.'),
        Lang::Ru => (&UNITS_RU, ','),
    };
    if bytes < 1024 {
        return format!("{bytes} {}", units[0]);
    }
    let mut unit = 1;
    let mut scale: u128 = 1024;
    while unit < units.len() - 1 && u128::from(bytes) >= scale * 1024 {
        unit += 1;
        scale *= 1024;
    }
    // Tenths of the unit, rounded half up.
    let mut tenths = (u128::from(bytes) * 10 + scale / 2) / scale;
    // 1023.96 KB rounds to 1024.0 KB: show it as 1.0 MB.
    if tenths >= 10_240 && unit < units.len() - 1 {
        unit += 1;
        tenths = (tenths + 512) / 1024;
    }
    format!("{}{sep}{} {}", tenths / 10, tenths % 10, units[unit])
}

/// A speed: "12.4 MB/s" / "12,4 МБ/с".
pub fn format_speed(bytes_per_sec: u64, lang: Lang) -> String {
    let per_second = match lang {
        Lang::En => "/s",
        Lang::Ru => "/с",
    };
    format!("{}{per_second}", format_size(bytes_per_sec, lang))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KB: u64 = 1024;
    const MB: u64 = 1024 * KB;
    const GB: u64 = 1024 * MB;

    #[test]
    fn size_table_in_english() {
        let cases = [
            (0, "0 B"),
            (1, "1 B"),
            (1023, "1023 B"),
            (KB, "1.0 KB"),
            (1536, "1.5 KB"),
            (MB - 1, "1.0 MB"),
            (MB, "1.0 MB"),
            (316_030_362, "301.4 MB"),
            (812 * MB, "812.0 MB"),
            (GB, "1.0 GB"),
            (5 * GB + GB / 4, "5.3 GB"),
            (1024 * GB, "1.0 TB"),
            (u64::MAX, "16777216.0 TB"),
        ];
        for (bytes, want) in cases {
            assert_eq!(format_size(bytes, Lang::En), want, "{bytes}");
        }
    }

    #[test]
    fn size_table_in_russian() {
        let cases = [
            (0, "0 Б"),
            (1023, "1023 Б"),
            (KB, "1,0 КБ"),
            (316_030_362, "301,4 МБ"),
            (812 * MB, "812,0 МБ"),
            (GB, "1,0 ГБ"),
            (1024 * GB, "1,0 ТБ"),
        ];
        for (bytes, want) in cases {
            assert_eq!(format_size(bytes, Lang::Ru), want, "{bytes}");
        }
    }

    #[test]
    fn size_rounding_never_shows_1024() {
        // 1023.96 KB would print as "1024.0 KB".
        assert_eq!(format_size(1_048_550, Lang::En), "1.0 MB");
        assert_eq!(format_size(1_048_550, Lang::Ru), "1,0 МБ");
        assert_eq!(format_size(1023 * KB + 51, Lang::En), "1023.0 KB");
    }

    #[test]
    fn speed_table() {
        assert_eq!(format_speed(0, Lang::En), "0 B/s");
        assert_eq!(format_speed(13_002_342, Lang::En), "12.4 MB/s");
        assert_eq!(format_speed(13_002_342, Lang::Ru), "12,4 МБ/с");
        assert_eq!(format_speed(900, Lang::Ru), "900 Б/с");
    }

    fn ids(text: &str) -> Vec<String> {
        text.lines()
            .filter_map(|line| {
                let (id, _) = line.split_once('=')?;
                let id = id.trim_end();
                let first = id.chars().next()?;
                (first.is_ascii_alphabetic()
                    && id
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .then(|| id.to_string())
            })
            .collect()
    }

    #[test]
    fn ftl_files_parse() {
        for lang in [Lang::En, Lang::Ru] {
            for (name, text) in sources(lang) {
                if let Err((_, errors)) = FluentResource::try_new(text.to_string()) {
                    panic!("{}/{name}.ftl: {errors:?}", lang.code());
                }
                assert!(
                    text.starts_with('#'),
                    "{}/{name}.ftl has no header",
                    lang.code()
                );
            }
        }
    }

    #[test]
    fn ftl_files_follow_the_naming_scheme() {
        let names: Vec<&str> = sources(Lang::En).iter().map(|(n, _)| *n).collect();
        assert_eq!(names, FTL_FILES);
        for lang in [Lang::En, Lang::Ru] {
            for (name, text) in sources(lang) {
                for id in ids(text) {
                    assert!(
                        id.starts_with(&format!("{name}-")),
                        "{}/{name}.ftl: id {id}",
                        lang.code()
                    );
                }
            }
        }
    }

    #[test]
    fn english_and_russian_have_the_same_ids() {
        let en = sources(Lang::En);
        let ru = sources(Lang::Ru);
        for ((name, en_text), (_, ru_text)) in en.iter().zip(ru.iter()) {
            let mut en_ids = ids(en_text);
            let mut ru_ids = ids(ru_text);
            en_ids.sort();
            ru_ids.sort();
            assert_eq!(en_ids, ru_ids, "{name}.ftl");
        }
        let en_bundle = Localizer::new(Lang::En);
        let ru_bundle = Localizer::new(Lang::Ru);
        for (_, text) in en {
            for id in ids(text) {
                assert!(en_bundle.has(&id) && ru_bundle.has(&id), "{id}");
            }
        }
    }

    const SAMPLE_EN: &str = "\
test-hello = Hello
test-count = { $n ->
    [one] { $n } file
   *[other] { $n } files
}
test-name = Welcome, { $name }!
";
    const SAMPLE_RU: &str = "\
test-hello = Привет
test-count = { $n ->
    [one] { $n } файл
    [few] { $n } файла
   *[many] { $n } файлов
}
test-name = Добро пожаловать, { $name }!
";

    #[test]
    fn strings_resolve_in_both_languages() {
        let en = Localizer::from_texts(Lang::En, &[SAMPLE_EN]);
        let ru = Localizer::from_texts(Lang::Ru, &[SAMPLE_RU]);
        assert_eq!(en.get("test-hello"), "Hello");
        assert_eq!(ru.get("test-hello"), "Привет");
        assert_eq!(en.lang(), Lang::En);
        assert_eq!(ru.lang(), Lang::Ru);
    }

    #[test]
    fn variables_and_plurals() {
        let en = Localizer::from_texts(Lang::En, &[SAMPLE_EN]);
        let ru = Localizer::from_texts(Lang::Ru, &[SAMPLE_RU]);
        let n = |n| [("n", Arg::Num(n))];
        assert_eq!(en.get_args("test-count", &n(1)), "1 file");
        assert_eq!(en.get_args("test-count", &n(5)), "5 files");
        assert_eq!(ru.get_args("test-count", &n(1)), "1 файл");
        assert_eq!(ru.get_args("test-count", &n(3)), "3 файла");
        assert_eq!(ru.get_args("test-count", &n(5)), "5 файлов");
        // No isolation marks around the variable.
        let name = [("name", Arg::from("Steve"))];
        assert_eq!(en.get_args("test-name", &name), "Welcome, Steve!");
        assert_eq!(ru.get_args("test-name", &name), "Добро пожаловать, Steve!");
    }

    #[test]
    fn a_missing_id_gives_the_id() {
        let en = Localizer::from_texts(Lang::En, &[SAMPLE_EN]);
        assert_eq!(en.get("test-absent"), "test-absent");
        assert_eq!(en.get("test-absent"), "test-absent");
        assert_eq!(en.warned.borrow().len(), 1);
    }

    #[test]
    fn a_broken_file_keeps_its_good_entries() {
        let en = Localizer::from_texts(Lang::En, &["ok-one = One\nbroken = { \nok-two = Two\n"]);
        assert_eq!(en.get("ok-one"), "One");
    }
}
