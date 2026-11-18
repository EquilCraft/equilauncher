//! Admin contact lines shown when a profile cannot start, and the parser that
//! turns one line into text and links.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Contact lines exactly as the admin wrote them in `publisher.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Contacts(pub Vec<String>);

impl Contacts {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Every line split into text and links.
    pub fn lines(&self) -> Vec<Vec<ContactPart>> {
        self.0.iter().map(|line| parse_line(line)).collect()
    }
}

/// Lines joined by `; `, a link as `text (url)`.
impl fmt::Display for Contacts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, line) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("; ")?;
            }
            for part in parse_line(line) {
                match part {
                    ContactPart::Text(text) => f.write_str(&text)?,
                    ContactPart::Link { text, url } => write!(f, "{text} ({url})")?,
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContactPart {
    Text(String),
    Link { text: String, url: String },
}

const SCHEMES: [&str; 3] = ["http://", "https://", "mailto:"];

/// Splits a line into text and `[text](url)` links. Anything that is not a
/// valid link stays literal text; there are no escapes and no other Markdown.
pub fn parse_line(line: &str) -> Vec<ContactPart> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut rest = line;
    while let Some(ch) = rest.chars().next() {
        if ch == '['
            && let Some((link, len)) = parse_link(rest)
        {
            if !text.is_empty() {
                parts.push(ContactPart::Text(std::mem::take(&mut text)));
            }
            parts.push(link);
            rest = &rest[len..];
            continue;
        }
        text.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    if !text.is_empty() {
        parts.push(ContactPart::Text(text));
    }
    parts
}

/// A link at the start of `s` (which begins with `[`) and its byte length.
fn parse_link(s: &str) -> Option<(ContactPart, usize)> {
    let after_open = s.strip_prefix('[')?;
    let close = after_open.find(']')?;
    let text = &after_open[..close];
    if text.is_empty() || text.contains('[') {
        return None;
    }
    let after_text = after_open[close + 1..].strip_prefix('(')?;
    let end = after_text.find(')')?;
    let url = &after_text[..end];
    if url.is_empty() || url.contains(char::is_whitespace) || !has_scheme(url) {
        return None;
    }
    // `[`, `](` and `)` are one byte each.
    let len = 1 + close + 2 + end + 1;
    Some((
        ContactPart::Link {
            text: text.to_owned(),
            url: url.to_owned(),
        },
        len,
    ))
}

fn has_scheme(url: &str) -> bool {
    SCHEMES.iter().any(|scheme| {
        url.as_bytes()
            .get(..scheme.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(scheme.as_bytes()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> ContactPart {
        ContactPart::Text(s.to_owned())
    }

    fn link(t: &str, u: &str) -> ContactPart {
        ContactPart::Link {
            text: t.to_owned(),
            url: u.to_owned(),
        }
    }

    #[test]
    fn plain_line() {
        assert_eq!(parse_line("E-mail: a@b.c"), [text("E-mail: a@b.c")]);
    }

    #[test]
    fn empty_line_has_no_parts() {
        assert!(parse_line("").is_empty());
    }

    #[test]
    fn link_at_start_middle_and_end() {
        assert_eq!(
            parse_line("[a](https://x) tail"),
            [link("a", "https://x"), text(" tail")]
        );
        assert_eq!(
            parse_line("head [a](https://x) tail"),
            [text("head "), link("a", "https://x"), text(" tail")]
        );
        assert_eq!(
            parse_line("head [a](mailto:me@x.org)"),
            [text("head "), link("a", "mailto:me@x.org")]
        );
        assert_eq!(parse_line("[a](http://x)"), [link("a", "http://x")]);
    }

    #[test]
    fn two_links() {
        assert_eq!(
            parse_line("[a](https://x) and [b](https://y)"),
            [
                link("a", "https://x"),
                text(" and "),
                link("b", "https://y")
            ]
        );
    }

    #[test]
    fn scheme_is_case_insensitive() {
        assert_eq!(parse_line("[a](HTTPS://x)"), [link("a", "HTTPS://x")]);
    }

    #[test]
    fn other_schemes_and_spaces_stay_literal() {
        for line in [
            "[a](javascript:alert(1))",
            "[a](file:///etc/passwd)",
            "[a](https://x y)",
            "[a](ftp://x)",
        ] {
            assert_eq!(parse_line(line), [text(line)], "{line}");
        }
    }

    #[test]
    fn malformed_links_stay_literal() {
        for line in [
            "[a",
            "a](https://x)",
            "[a](",
            "[a]",
            "[](https://x)",
            "[a](https://x",
            "[a](https://x y",
            "[a](https://",
            "[a]( )",
        ] {
            assert_eq!(parse_line(line), [text(line)], "{line}");
        }
    }

    #[test]
    fn nested_open_bracket_links_the_inner_one() {
        assert_eq!(
            parse_line("[x [a](https://x)"),
            [text("[x "), link("a", "https://x")]
        );
    }

    #[test]
    fn non_ascii_text_is_kept() {
        assert_eq!(
            parse_line("Почта: [нам](mailto:a@b.c)!"),
            [text("Почта: "), link("нам", "mailto:a@b.c"), text("!")]
        );
    }

    #[test]
    fn display_joins_lines_and_expands_links() {
        let contacts = Contacts(vec![
            "Discord: [our server](https://discord.gg/x)".to_owned(),
            "E-mail: admin@example.org".to_owned(),
        ]);
        assert_eq!(
            contacts.to_string(),
            "Discord: our server (https://discord.gg/x); E-mail: admin@example.org"
        );
        assert_eq!(Contacts::default().to_string(), "");
    }

    #[test]
    fn lines_parse_each_entry() {
        let contacts = Contacts(vec!["a".to_owned(), "[b](https://x)".to_owned()]);
        assert_eq!(
            contacts.lines(),
            [vec![text("a")], vec![link("b", "https://x")]]
        );
    }

    #[test]
    fn serde_round_trip_is_a_plain_array() {
        let contacts = Contacts(vec!["a".to_owned(), "b".to_owned()]);
        let json = serde_json::to_string(&contacts).unwrap();
        assert_eq!(json, r#"["a","b"]"#);
        let back: Contacts = serde_json::from_str(&json).unwrap();
        assert_eq!(back, contacts);
    }
}
