//! `${name}` substitution.

/// Replaces `${name}` (name is `[A-Za-z0-9_]+`) using `lookup`.
///
/// Unknown names and malformed `${` sequences are kept verbatim. There are no
/// escapes and the result is never re-scanned.
pub fn substitute(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let name_len = after
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let closed = after.as_bytes().get(name_len) == Some(&b'}');
        if name_len > 0 && closed {
            let name = &after[..name_len];
            match lookup(name) {
                Some(value) => out.push_str(&value),
                None => {
                    out.push_str("${");
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &after[name_len + 1..];
        } else {
            // Keep the `$` and rescan from the `{`, which may not start anything.
            out.push('$');
            rest = &rest[start + 1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(name: &str) -> Option<String> {
        match name {
            "a" => Some("1".into()),
            "b_2" => Some("two".into()),
            "self" => Some("${a}".into()),
            "empty" => Some(String::new()),
            "ю" => Some("never".into()),
            _ => None,
        }
    }

    #[test]
    fn table() {
        let cases = [
            ("", ""),
            ("plain", "plain"),
            ("${a}", "1"),
            ("x ${a} y", "x 1 y"),
            ("${a}${b_2}", "1two"),
            ("${a}${a}${a}", "111"),
            ("${unknown}", "${unknown}"),
            ("${}", "${}"),
            ("${", "${"),
            ("text ${", "text ${"),
            ("${a", "${a"),
            ("${a b}", "${a b}"),
            ("$x", "$x"),
            ("$", "$"),
            ("$$", "$$"),
            ("$${a}", "$1"),
            ("${${a}}", "${1}"),
            ("${self}", "${a}"),
            ("${empty}x", "x"),
            ("{a}", "{a}"),
            ("привет ${a} мир", "привет 1 мир"),
            ("${ю}", "${ю}"),
            ("é${a}é", "é1é"),
            ("${a}}", "1}"),
        ];
        for (input, want) in cases {
            assert_eq!(substitute(input, lookup), want, "input {input:?}");
        }
    }
}
